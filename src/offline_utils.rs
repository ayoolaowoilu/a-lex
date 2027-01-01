use anyhow::{Context, anyhow};
#[cfg(feature = "local-build")]
use reqwest::Client;
use serde_json::Value;
#[cfg(any(feature = "local-build", test))]
use std::io::{Cursor, Read};
use std::path::{Path as FsPath, PathBuf};
#[cfg(feature = "local-build")]
use std::time::Duration;
use std::{error::Error, fmt};
#[cfg(any(feature = "local-build", test))]
use zip::ZipArchive;

#[cfg(any(feature = "local-build", test))]
pub(crate) const MAX_OFFLINE_UNPACKED_BYTES: u64 = 100 * 1024 * 1024;

#[derive(Debug)]
pub(crate) struct SettingsValidationError {
    pub(crate) path: String,
    message: String,
}

impl SettingsValidationError {
    pub(crate) fn new(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for SettingsValidationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for SettingsValidationError {}

pub(crate) fn github_repository_parts(repository: &str) -> anyhow::Result<(String, String)> {
    let url = reqwest::Url::parse(repository).context("enter a valid GitHub repository URL")?;
    let segments: Vec<_> = url
        .path_segments()
        .ok_or_else(|| anyhow!("enter a GitHub repository URL"))?
        .filter(|segment| !segment.is_empty())
        .collect();
    if url.scheme() != "https"
        || url.host_str() != Some("github.com")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || segments.len() != 2
        || url.query().is_some()
        || url.fragment().is_some()
    {
        anyhow::bail!("repository must be https://github.com/owner/repository");
    }
    let repo = segments[1].strip_suffix(".git").unwrap_or(segments[1]);
    if segments[0].chars().any(|ch| matches!(ch, '%' | '\\'))
        || repo.chars().any(|ch| matches!(ch, '%' | '\\'))
    {
        anyhow::bail!("GitHub owner and repository must use plain URL path segments");
    }
    Ok((segments[0].to_owned(), repo.to_owned()))
}

pub(crate) fn validate_offline_config(config: &Value) -> Result<(), SettingsValidationError> {
    let offline = config.get("offline").unwrap_or(&Value::Null);
    let source = offline
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or("fallback");
    if !matches!(source, "fallback" | "github" | "upload") {
        return Err(SettingsValidationError::new(
            "/offline/source",
            "offline source must be fallback, github, or upload",
        ));
    }
    if source == "github" {
        let repository = offline
            .get("repository")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                SettingsValidationError::new("/offline/repository", "enter a GitHub repository URL")
            })?;
        github_repository_parts(repository).map_err(|error| {
            SettingsValidationError::new("/offline/repository", error.to_string())
        })?;
        let branch = offline
            .get("branch")
            .and_then(Value::as_str)
            .unwrap_or("main");
        if branch.trim().is_empty() || branch.len() > 200 || branch.chars().any(char::is_control) {
            return Err(SettingsValidationError::new(
                "/offline/branch",
                "GitHub branch must be 1–200 characters",
            ));
        }
    }
    if let Some(directory) = offline.get("directory").and_then(Value::as_str) {
        if !directory.trim().is_empty() {
            safe_relative_path(directory).map_err(|error| {
                SettingsValidationError::new("/offline/directory", error.to_string())
            })?;
        }
    }
    for (field, limit) in [("title", 100), ("message", 500)] {
        if offline
            .get(field)
            .and_then(Value::as_str)
            .is_some_and(|text| text.len() > limit || text.chars().any(char::is_control))
        {
            let path = match field {
                "title" => "/offline/title",
                _ => "/offline/message",
            };
            return Err(SettingsValidationError::new(
                path,
                format!("offline {field} must be at most {limit} characters"),
            ));
        }
    }
    Ok(())
}

pub(crate) fn safe_relative_path(value: &str) -> anyhow::Result<PathBuf> {
    let mut path = PathBuf::new();
    for component in FsPath::new(value).components() {
        match component {
            std::path::Component::Normal(part) => path.push(part),
            std::path::Component::CurDir => {}
            _ => anyhow::bail!("offline site directory must be a relative path"),
        }
    }
    if value.chars().any(char::is_control) {
        anyhow::bail!("offline site directory contains an invalid character");
    }
    Ok(path)
}

#[cfg(feature = "local-build")]
pub(crate) async fn fetch_github_archive(
    repository: &str,
    branch: &str,
    token: Option<&str>,
) -> anyhow::Result<Vec<u8>> {
    let (owner, repo) = github_repository_parts(repository)?;
    let mut url = reqwest::Url::parse("https://api.github.com/")?;
    url.path_segments_mut()
        .map_err(|_| anyhow!("could not construct GitHub archive URL"))?
        .extend(["repos", &owner, &repo, "zipball", branch]);
    let client = Client::builder()
        .timeout(Duration::from_secs(45))
        .user_agent("A-LEX static-site-builder")
        .build()?;
    let mut request = client
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let mut response = request
        .send()
        .await
        .context("could not connect to GitHub")?
        .error_for_status()
        .context(
            "GitHub could not access the repository or branch; check its URL and token access",
        )?;
    if response
        .content_length()
        .is_some_and(|length| length > 50 * 1024 * 1024)
    {
        anyhow::bail!("GitHub site archive exceeds the 50 MB download limit");
    }
    let mut archive = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if archive.len() + chunk.len() > 50 * 1024 * 1024 {
            anyhow::bail!("GitHub site archive exceeds the 50 MB download limit");
        }
        archive.extend_from_slice(&chunk);
    }
    Ok(archive)
}

#[cfg(any(feature = "local-build", test))]
pub(crate) fn extract_offline_archive(
    bytes: &[u8],
    destination: &FsPath,
    directory: &str,
    strip_github_root: bool,
) -> anyhow::Result<()> {
    let selected_directory = safe_relative_path(directory)?;
    let mut archive =
        ZipArchive::new(Cursor::new(bytes)).context("offline site is not a valid ZIP archive")?;
    if archive.len() > 2000 {
        anyhow::bail!("offline site ZIP contains too many files (maximum 2,000)");
    }
    std::fs::create_dir_all(destination)?;
    let mut total_size = 0u64;
    let mut files_written = 0usize;
    let mut has_index = false;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let mut entry_path = entry
            .enclosed_name()
            .ok_or_else(|| anyhow!("offline site ZIP contains an unsafe file path"))?
            .to_owned();
        if entry.is_dir() {
            continue;
        }
        if entry
            .unix_mode()
            .map(|mode| mode & 0o170000 == 0o120000)
            .unwrap_or(false)
        {
            anyhow::bail!("offline site ZIP must not contain symbolic links");
        }
        if strip_github_root {
            let mut components = entry_path.components();
            if !matches!(components.next(), Some(std::path::Component::Normal(_))) {
                continue;
            }
            entry_path = components.collect();
        }
        let relative = match entry_path.strip_prefix(&selected_directory) {
            Ok(path) => path,
            Err(_) => continue,
        };
        if relative.as_os_str().is_empty() {
            continue;
        }
        let remaining_size = MAX_OFFLINE_UNPACKED_BYTES - total_size;
        if entry.size() > remaining_size {
            anyhow::bail!("offline site ZIP expands beyond the 100 MB limit");
        }
        let mut contents = Vec::new();
        (&mut entry)
            .take(remaining_size + 1)
            .read_to_end(&mut contents)?;
        if contents.len() as u64 > remaining_size {
            anyhow::bail!("offline site ZIP expands beyond the 100 MB limit");
        }
        if contents.len() as u64 != entry.size() {
            anyhow::bail!("offline site ZIP contains a file with an invalid size");
        }
        total_size += contents.len() as u64;
        let output = destination.join(relative);
        if let Some(parent) = output.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&output, contents)?;
        has_index |= relative == FsPath::new("index.html");
        files_written += 1;
    }
    if files_written == 0 || !has_index {
        anyhow::bail!("offline site directory must contain an index.html file");
    }
    Ok(())
}

#[cfg(feature = "local-build")]
pub(crate) async fn write_offline_fallback(
    config: &Value,
    destination: &FsPath,
) -> anyhow::Result<()> {
    tokio::fs::create_dir_all(destination).await?;
    let offline = config.get("offline").unwrap_or(&Value::Null);
    let title = offline
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("You're offline");
    let message = offline
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("Reconnect to the internet and try again.");
    let html = format!(
        "<!doctype html><html lang=\"en\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><meta name=\"theme-color\" content=\"#5b4dff\"><title>{}</title><style>*{{box-sizing:border-box}}body{{margin:0;min-height:100vh;display:grid;place-items:center;background:#f7f7fb;color:#202034;font:16px system-ui,sans-serif}}main{{width:min(440px,calc(100% - 40px));padding:36px;border-radius:20px;background:#fff;box-shadow:0 18px 55px #28234a18;text-align:center}}.mark{{margin:auto auto 22px;width:52px;height:52px;border-radius:16px;background:#5b4dff;color:#fff;display:grid;place-items:center;font-size:26px;font-weight:800}}h1{{font-size:24px;letter-spacing:-.04em}}p{{color:#77778b;line-height:1.6}}button{{margin-top:12px;padding:12px 20px;border:0;border-radius:11px;background:#5b4dff;color:#fff;font-weight:700}}</style><main><div class=\"mark\">A</div><h1>{}</h1><p>{}</p><button onclick=\"Android.reloadWebsite()\">Try again</button></main></html>",
        escape_html(title),
        escape_html(title),
        escape_html(message)
    );
    tokio::fs::write(destination.join("index.html"), html).await?;
    Ok(())
}

#[cfg(feature = "local-build")]
fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
