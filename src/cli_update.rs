use reqwest::{Client, Url};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, OpenOptions},
    io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::io::AsyncWriteExt;

const INTERNAL_UPDATE_AGENT: &str = "--__alex-update-agent";
const RELEASE_API_URL: &str = "https://api.github.com/repos/ayoolaowoilu/a-lex/releases/latest";
const CHECK_INTERVAL: Duration = Duration::from_secs(3 * 24 * 60 * 60);
const RETRY_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
const STALE_LOCK_AGE: Duration = Duration::from_secs(24 * 60 * 60);
const MAX_RELEASE_METADATA_BYTES: usize = 512 * 1024;
const MAX_CHECKSUM_BYTES: usize = 128 * 1024;
const MAX_CLI_BINARY_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    assets: Vec<GithubAsset>,
}

#[derive(Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

struct UpdateLock(PathBuf);

impl Drop for UpdateLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub(super) fn is_update_agent(arguments: &[String]) -> bool {
    arguments
        .first()
        .is_some_and(|argument| argument == INTERNAL_UPDATE_AGENT)
}

pub(super) fn start_background_check() {
    if cfg!(debug_assertions)
        || env::var_os("ALEX_NO_UPDATE").is_some()
        || release_asset_name().is_none()
    {
        return;
    }

    let Ok(config_dir) = crate::cli_config::config_dir() else {
        return;
    };
    if fs::create_dir_all(&config_dir).is_err() {
        return;
    }

    let state_path = config_dir.join("cli-update-next-check");
    let now = unix_now();
    let next_check = fs::read_to_string(&state_path)
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(0);
    if !is_due(next_check, now) {
        return;
    }

    let lock_path = config_dir.join("cli-update.lock");
    if !acquire_lock(&lock_path) {
        return;
    }
    if write_next_check(&state_path, now, RETRY_INTERVAL).is_err() {
        let _ = fs::remove_file(&lock_path);
        return;
    }

    let Ok(executable) = env::current_exe() else {
        let _ = fs::remove_file(&lock_path);
        return;
    };
    let mut command = Command::new(executable);
    command
        .arg(INTERNAL_UPDATE_AGENT)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }

    if command.spawn().is_err() {
        let _ = fs::remove_file(&lock_path);
    }
}

pub(super) async fn run_background_agent() {
    if cfg!(debug_assertions) || env::var_os("ALEX_NO_UPDATE").is_some() {
        return;
    }

    let Ok(config_dir) = crate::cli_config::config_dir() else {
        return;
    };
    let lock_path = config_dir.join("cli-update.lock");
    let Ok(_lock_file) = OpenOptions::new().write(true).open(&lock_path) else {
        return;
    };
    let _lock = UpdateLock(lock_path);

    let state_path = config_dir.join("cli-update-next-check");
    let success = check_and_apply_update(&config_dir).await.is_ok();
    let interval = if success {
        CHECK_INTERVAL
    } else {
        RETRY_INTERVAL
    };
    let _ = write_next_check(&state_path, unix_now(), interval);
}

async fn check_and_apply_update(config_dir: &Path) -> anyhow::Result<()> {
    let client = Client::builder()
        .user_agent(concat!("A-LEX/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(5))
        .build()?;
    let release_bytes = fetch_bytes(
        &client,
        RELEASE_API_URL,
        MAX_RELEASE_METADATA_BYTES as u64,
        Duration::from_secs(20),
        is_github_api_response,
    )
    .await?;
    let release: GithubRelease = serde_json::from_slice(&release_bytes)?;
    let Some(latest) = parse_release_version(&release.tag_name) else {
        anyhow::bail!("latest A-LEX release has an invalid version tag");
    };
    let Some(current) = parse_release_version(env!("CARGO_PKG_VERSION")) else {
        anyhow::bail!("current A-LEX version is invalid");
    };
    if latest <= current {
        return Ok(());
    }

    let Some(asset_name) = release_asset_name() else {
        return Ok(());
    };
    let Some(binary_url) = release
        .assets
        .iter()
        .find(|asset| asset.name == asset_name)
        .map(|asset| asset.browser_download_url.as_str())
    else {
        return Ok(());
    };
    let Some(checksum_url) = release
        .assets
        .iter()
        .find(|asset| asset.name == "SHA256SUMS.txt")
        .map(|asset| asset.browser_download_url.as_str())
    else {
        anyhow::bail!("latest A-LEX release does not include its checksum file");
    };
    validate_release_asset_url(binary_url)?;
    validate_release_asset_url(checksum_url)?;

    let checksum_bytes = fetch_bytes(
        &client,
        checksum_url,
        MAX_CHECKSUM_BYTES as u64,
        Duration::from_secs(30),
        is_github_asset_response,
    )
    .await?;
    let checksum_text = std::str::from_utf8(&checksum_bytes)?;
    let expected_checksum = checksum_for_asset(checksum_text, asset_name).ok_or_else(|| {
        anyhow::anyhow!("latest A-LEX release has no valid checksum for {asset_name}")
    })?;

    let staging_dir = config_dir.join("updates");
    tokio::fs::create_dir_all(&staging_dir).await?;
    let staged_binary = staging_dir.join(format!("alex-update-{}", std::process::id()));
    let download_result =
        download_verified(&client, binary_url, &expected_checksum, &staged_binary).await;
    if let Err(error) = download_result {
        let _ = tokio::fs::remove_file(&staged_binary).await;
        return Err(error);
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tokio::fs::set_permissions(&staged_binary, fs::Permissions::from_mode(0o755)).await?;
    }
    self_replace::self_replace(&staged_binary)?;
    tokio::fs::remove_file(staged_binary).await?;
    Ok(())
}

async fn fetch_bytes(
    client: &Client,
    url: &str,
    max_bytes: u64,
    timeout: Duration,
    validate_response_url: fn(&Url) -> bool,
) -> anyhow::Result<Vec<u8>> {
    let mut response = client
        .get(url)
        .timeout(timeout)
        .send()
        .await?
        .error_for_status()?;
    if !validate_response_url(response.url()) {
        anyhow::bail!("GitHub returned data from an unexpected host");
    }
    if response
        .content_length()
        .is_some_and(|length| length > max_bytes)
    {
        anyhow::bail!("GitHub update response exceeded the size limit");
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if (bytes.len() as u64).saturating_add(chunk.len() as u64) > max_bytes {
            anyhow::bail!("GitHub update response exceeded the size limit");
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn download_verified(
    client: &Client,
    url: &str,
    expected_checksum: &str,
    destination: &Path,
) -> anyhow::Result<()> {
    let mut response = client
        .get(url)
        .timeout(Duration::from_secs(10 * 60))
        .send()
        .await?
        .error_for_status()?;
    if !is_github_asset_response(response.url()) {
        anyhow::bail!("CLI update download redirected to an unexpected host");
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_CLI_BINARY_BYTES)
    {
        anyhow::bail!("CLI update exceeds the size limit");
    }

    let mut file = tokio::fs::File::create(destination).await?;
    let mut digest = Sha256::new();
    let mut downloaded = 0u64;
    while let Some(chunk) = response.chunk().await? {
        downloaded = downloaded
            .checked_add(chunk.len() as u64)
            .ok_or_else(|| anyhow::anyhow!("CLI update size overflowed"))?;
        if downloaded > MAX_CLI_BINARY_BYTES {
            anyhow::bail!("CLI update exceeds the size limit");
        }
        digest.update(&chunk);
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    drop(file);

    let actual_checksum = format!("{:x}", digest.finalize());
    if actual_checksum != expected_checksum {
        let _ = tokio::fs::remove_file(destination).await;
        anyhow::bail!("CLI update checksum verification failed");
    }
    Ok(())
}

fn acquire_lock(path: &Path) -> bool {
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(_) => true,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let stale = fs::metadata(path)
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(|modified| modified.elapsed().ok())
                .is_some_and(|age| age >= STALE_LOCK_AGE);
            if stale && fs::remove_file(path).is_ok() {
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(path)
                    .is_ok()
            } else {
                false
            }
        }
        Err(_) => false,
    }
}

fn write_next_check(path: &Path, now: u64, interval: Duration) -> io::Result<()> {
    fs::write(
        path,
        now.saturating_add(interval.as_secs())
            .to_string()
            .as_bytes(),
    )
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn is_due(next_check: u64, now: u64) -> bool {
    next_check <= now
}

fn parse_release_version(value: &str) -> Option<(u64, u64, u64)> {
    let version = value.strip_prefix('v').unwrap_or(value);
    let mut components = version.split('.');
    let major = components.next()?.parse().ok()?;
    let minor = components.next()?.parse().ok()?;
    let patch = components.next()?.parse().ok()?;
    if components.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn checksum_for_asset(checksums: &str, asset_name: &str) -> Option<String> {
    checksums.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        let checksum = fields.next()?;
        let filename = fields.next()?.trim_start_matches('*');
        (filename == asset_name
            && checksum.len() == 64
            && checksum.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| checksum.to_ascii_lowercase())
    })
}

fn release_asset_name() -> Option<&'static str> {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        return Some("alex-windows-x86_64.exe");
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        return Some("alex-linux-x86_64");
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        return Some("alex-macos-arm64");
    }
    #[allow(unreachable_code)]
    None
}

fn is_github_api_response(url: &Url) -> bool {
    url.scheme() == "https"
        && url.host_str() == Some("api.github.com")
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
}

fn validate_release_asset_url(value: &str) -> anyhow::Result<()> {
    let url = Url::parse(value)?;
    if !is_github_asset_url(&url)
        || !url
            .path()
            .starts_with("/ayoolaowoilu/a-lex/releases/download/")
    {
        anyhow::bail!("A-LEX update asset URL is not an official release asset");
    }
    Ok(())
}

fn is_github_asset_url(url: &Url) -> bool {
    url.scheme() == "https"
        && url.host_str() == Some("github.com")
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
}

fn is_github_asset_response(url: &Url) -> bool {
    url.scheme() == "https"
        && url
            .host_str()
            .is_some_and(|host| host == "github.com" || host.ends_with(".githubusercontent.com"))
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
}

#[cfg(test)]
mod tests {
    use super::{
        CHECK_INTERVAL, RETRY_INTERVAL, checksum_for_asset, is_due, parse_release_version,
        unix_now, write_next_check,
    };
    use std::{fs, time::Duration};

    #[test]
    fn release_versions_compare_as_numeric_components() {
        assert!(
            parse_release_version("v1.10.0").unwrap() > parse_release_version("1.9.9").unwrap()
        );
        assert_eq!(
            parse_release_version("v0.1.0"),
            parse_release_version("0.1.0")
        );
        assert!(parse_release_version("v1.2.3-preview").is_none());
    }

    #[test]
    fn update_checks_obey_success_and_retry_intervals() {
        let now = unix_now();
        let success = now.saturating_add(CHECK_INTERVAL.as_secs());
        let retry = now.saturating_add(RETRY_INTERVAL.as_secs());
        assert!(!is_due(success, now));
        assert!(!is_due(retry, now));
        assert!(is_due(success, success));
        assert!(is_due(retry, retry));
    }

    #[test]
    fn checksum_parser_matches_the_exact_release_asset_name() {
        let checksums = format!(
            "{}  alex-linux-x86_64\n{}  other-file",
            "a".repeat(64),
            "b".repeat(64)
        );
        assert_eq!(
            checksum_for_asset(&checksums, "alex-linux-x86_64"),
            Some("a".repeat(64))
        );
        assert_eq!(
            checksum_for_asset(&checksums, "alex-windows-x86_64.exe"),
            None
        );
    }

    #[test]
    fn next_check_timestamp_is_persisted() {
        let path = std::env::temp_dir().join(format!("alex-update-state-{}", std::process::id()));
        let _ = fs::remove_file(&path);
        write_next_check(&path, 100, Duration::from_secs(300)).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "400");
        fs::remove_file(path).unwrap();
    }
}
