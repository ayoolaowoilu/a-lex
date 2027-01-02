use anyhow::{Context, anyhow};
use reqwest::{Client, Url};
use serde::Deserialize;
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self as std_fs, File},
    io::{self, IsTerminal, Write},
    ops::Deref,
    path::{Path, PathBuf},
    process::Output,
    time::Duration,
};
use tokio::{fs as async_fs, io::AsyncWriteExt, process::Command};
use zip::ZipArchive;

const BUILD_TOOL_LINKS_URL: &str =
    "https://raw.githubusercontent.com/ayoolaowoilu/a-lex/main/build-tool-links.json";
const MAX_BUILD_TOOL_LINKS_BYTES: usize = 64 * 1024;
const MAX_ARCHIVE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const ANDROID_PACKAGE_PATHS: [&str; 3] = [
    "platforms/android-35",
    "build-tools/35.0.0",
    "platform-tools",
];
const LEGACY_ANDROID_PACKAGE_FILE: &str =
    "platform-tools\nplatforms;android-35\nbuild-tools;35.0.0\n";

#[derive(Clone)]
pub(crate) struct Toolchain {
    pub keytool: PathBuf,
    pub gradle: PathBuf,
    pub sdk_root: PathBuf,
    pub apksigner: PathBuf,
    pub(super) java_home: PathBuf,
}

impl Toolchain {
    pub(crate) fn configure_command(&self, command: &mut Command) -> anyhow::Result<()> {
        let mut paths = vec![
            self.java_home.join("bin"),
            self.sdk_root.join("cmdline-tools/latest/bin"),
            self.sdk_root.join("platform-tools"),
            self.sdk_root.join("build-tools/35.0.0"),
        ];
        if let Some(path) = env::var_os("PATH") {
            paths.extend(env::split_paths(&path));
        }
        command
            .env("JAVA_HOME", &self.java_home)
            .env("ANDROID_HOME", &self.sdk_root)
            .env("ANDROID_SDK_ROOT", &self.sdk_root)
            .env(
                "PATH",
                env::join_paths(paths).context("could not configure toolchain PATH")?,
            );
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum OperatingSystem {
    Windows,
    Linux,
    MacOs,
}

impl OperatingSystem {
    fn current() -> anyhow::Result<Self> {
        match (env::consts::OS, env::consts::ARCH) {
            ("windows", "x86_64") => Ok(Self::Windows),
            ("linux", "x86_64") => Ok(Self::Linux),
            ("macos", "aarch64") => Ok(Self::MacOs),
            (os, arch) => anyhow::bail!(
                "automatic Android build-tool setup is not supported on {os}/{arch}; supported targets are Windows x86-64, Linux x86-64, and Apple Silicon macOS"
            ),
        }
    }

    fn adoptium_os(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Linux => "linux",
            Self::MacOs => "mac",
        }
    }

    fn archive_type(self) -> &'static str {
        match self {
            Self::Windows => "zip",
            Self::Linux | Self::MacOs => "tar.gz",
        }
    }

    fn sdk_host_os(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Linux => "linux",
            Self::MacOs => "macosx",
        }
    }

    fn executable(self, directory: &Path, name: &str) -> PathBuf {
        directory
            .join("bin")
            .join(if matches!(self, Self::Windows) {
                format!("{name}.exe")
            } else {
                name.to_owned()
            })
    }

    fn sdkmanager(self, sdk_root: &Path) -> PathBuf {
        sdk_root
            .join("cmdline-tools")
            .join("latest")
            .join("bin")
            .join(if matches!(self, Self::Windows) {
                "sdkmanager.bat"
            } else {
                "sdkmanager"
            })
    }

    fn android_cli(self, sdk_root: &Path) -> PathBuf {
        let bin = sdk_root.join("cmdline-tools").join("latest").join("bin");
        let names = if matches!(self, Self::Windows) {
            &["android.bat", "android.exe", "android.cmd", "android"][..]
        } else {
            &["android"][..]
        };
        names
            .iter()
            .map(|name| bin.join(name))
            .find(|path| path.is_file())
            .unwrap_or_else(|| bin.join(names[0]))
    }

    fn gradle(self, gradle_home: &Path) -> PathBuf {
        gradle_home
            .join("bin")
            .join(if matches!(self, Self::Windows) {
                "gradle.bat"
            } else {
                "gradle"
            })
    }

    fn apksigner(self, sdk_root: &Path) -> PathBuf {
        sdk_root
            .join("build-tools")
            .join("35.0.0")
            .join(if matches!(self, Self::Windows) {
                "apksigner.bat"
            } else {
                "apksigner"
            })
    }
}

#[derive(Deserialize)]
struct AdoptiumAsset {
    binary: AdoptiumBinary,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct BuildToolLinks {
    manifest_version: u32,
    jdk_metadata_url: String,
    gradle_archive_url: String,
    gradle_sha256: String,
    android_repository_url: String,
}

#[derive(Deserialize)]
struct AdoptiumBinary {
    package: DownloadPackage,
}

#[derive(Deserialize)]
struct DownloadPackage {
    link: String,
    checksum: String,
}

#[derive(Clone)]
enum Checksum {
    Sha1(String),
    Sha256(String),
}

struct TemporaryDirectory(PathBuf);

impl Deref for TemporaryDirectory {
    type Target = Path;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for TemporaryDirectory {
    fn drop(&mut self) {
        if let Err(error) = std_fs::remove_dir_all(&self.0)
            && error.kind() != io::ErrorKind::NotFound
        {
            crate::terminal::warning(format!(
                "Could not remove temporary toolchain directory {}: {error}",
                self.0.display()
            ));
        }
    }
}

pub(crate) async fn ensure() -> anyhow::Result<Toolchain> {
    let platform = OperatingSystem::current()?;
    let home = home_directory()?;
    let install_root = home.join(".alex").join("toolchains");
    async_fs::create_dir_all(&install_root).await?;
    let client = Client::builder()
        .user_agent(concat!("A-LEX/", env!("CARGO_PKG_VERSION")))
        .build()?;
    let mut build_tool_links = None;

    let java_home = match find_system_jdk(platform) {
        Some(java_home) => {
            crate::terminal::info("Using the existing Java 17 installation.");
            java_home
        }
        None => {
            let java_home = install_root.join("jdk-17");
            ensure_jdk(
                &client,
                platform,
                &install_root,
                &java_home,
                &mut build_tool_links,
            )
            .await?;
            java_home
        }
    };

    let gradle_home = install_root.join("gradle-8.9");
    let gradle = match find_system_gradle(platform, &java_home) {
        Some(gradle) => {
            crate::terminal::info("Using the existing Gradle installation.");
            gradle
        }
        None => {
            ensure_gradle(
                &client,
                &install_root,
                &gradle_home,
                &java_home,
                &mut build_tool_links,
            )
            .await?;
            platform.gradle(&gradle_home)
        }
    };

    let managed_sdk = install_root.join("android-sdk");
    let sdk_root =
        find_system_sdk(&home, platform, &managed_sdk).unwrap_or_else(|| managed_sdk.clone());
    async_fs::create_dir_all(&sdk_root).await?;
    let sdkmanager = platform.sdkmanager(&sdk_root);
    let android_cli = platform.android_cli(&sdk_root);
    let android_packages_present =
        android_sdk_packages_present(&sdk_root, &platform.apksigner(&sdk_root));
    if !android_packages_present && !sdkmanager.is_file() && !android_cli.is_file() {
        install_command_line_tools(
            &client,
            platform,
            &install_root,
            &sdk_root,
            &mut build_tool_links,
        )
        .await?;
    }

    let keytool = platform.executable(&java_home, "keytool");
    let toolchain = Toolchain {
        keytool,
        gradle,
        sdk_root: sdk_root.clone(),
        apksigner: platform.apksigner(&sdk_root),
        java_home,
    };
    ensure_android_packages(&toolchain, &sdkmanager, &android_cli).await?;
    Ok(toolchain)
}

fn find_system_jdk(platform: OperatingSystem) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(java_home) = env::var_os("JAVA_HOME") {
        candidates.push(PathBuf::from(java_home));
    }
    if let Some(path) = env::var_os("PATH") {
        for directory in env::split_paths(&path) {
            if let Some(home) = directory.parent() {
                candidates.push(home.to_path_buf());
            }
        }
    }
    candidates
        .into_iter()
        .map(|candidate| normalize_java_home(&candidate))
        .find(|home| {
            java_is_17(&platform.executable(home, "java"))
                && platform.executable(home, "keytool").is_file()
        })
}

fn normalize_java_home(candidate: &Path) -> PathBuf {
    let mac_home = candidate.join("Contents").join("Home");
    if mac_home.join("bin").join("java").is_file() {
        mac_home
    } else {
        candidate.to_path_buf()
    }
}

fn find_system_gradle(platform: OperatingSystem, java_home: &Path) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    for directory in env::split_paths(&path) {
        let candidate = directory.join(if matches!(platform, OperatingSystem::Windows) {
            "gradle.bat"
        } else {
            "gradle"
        });
        if candidate.is_file() && gradle_is_usable(&candidate, java_home) {
            return Some(candidate);
        }
    }
    None
}

fn gradle_is_usable(gradle: &Path, java_home: &Path) -> bool {
    let mut command = if cfg!(windows) {
        let mut command = std::process::Command::new("cmd");
        command.arg("/C").arg(gradle).arg("--version");
        command
    } else {
        let mut command = std::process::Command::new(gradle);
        command.arg("--version");
        command
    };
    let mut paths = vec![java_home.join("bin")];
    if let Some(path) = env::var_os("PATH") {
        paths.extend(env::split_paths(&path));
    }
    let Ok(path) = env::join_paths(paths) else {
        return false;
    };
    let output: anyhow::Result<Output> = command
        .env("JAVA_HOME", java_home)
        .env("PATH", path)
        .output()
        .map_err(Into::into);
    let Ok(output) = output else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let Some(version) = text.lines().find_map(|line| line.strip_prefix("Gradle ")) else {
        return false;
    };
    let mut parts = version.split('.');
    let major = parts.next().and_then(|part| part.parse::<u32>().ok());
    let minor = parts.next().and_then(|part| part.parse::<u32>().ok());
    matches!((major, minor), (Some(8), Some(9)))
}

fn find_system_sdk(home: &Path, platform: OperatingSystem, managed_sdk: &Path) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(sdk) = env::var_os("ANDROID_HOME").or_else(|| env::var_os("ANDROID_SDK_ROOT")) {
        candidates.push(PathBuf::from(sdk));
    }
    candidates.push(managed_sdk.to_path_buf());
    candidates.push(match platform {
        OperatingSystem::Windows => env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.to_path_buf())
            .join("Android/Sdk"),
        OperatingSystem::Linux => home.join("Android/Sdk"),
        OperatingSystem::MacOs => home.join("Library/Android/sdk"),
    });
    candidates.into_iter().find(|path| path.exists())
}

fn home_directory() -> anyhow::Result<PathBuf> {
    env::var_os("USERPROFILE")
        .or_else(|| env::var_os("HOME"))
        .map(PathBuf::from)
        .ok_or_else(|| anyhow!("could not determine the current user's home directory"))
}

async fn ensure_jdk(
    client: &Client,
    platform: OperatingSystem,
    install_root: &Path,
    java_home: &Path,
    cached_links: &mut Option<BuildToolLinks>,
) -> anyhow::Result<()> {
    let java = platform.executable(java_home, "java");
    if java.is_file() && platform.executable(java_home, "keytool").is_file() && java_is_17(&java) {
        crate::terminal::info("Using the cached JDK 17 installation.");
        return Ok(());
    }

    crate::terminal::info("Preparing JDK 17 (one-time download)...");
    let links = build_tool_links(client, cached_links).await?;
    if async_fs::try_exists(java_home).await? {
        async_fs::remove_dir_all(java_home).await?;
    }
    let metadata_url = adoptium_metadata_url(platform, &links.jdk_metadata_url)?;
    let response = client
        .get(metadata_url)
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .context("could not contact the Eclipse Adoptium JDK service")?
        .error_for_status()
        .context("Eclipse Adoptium did not provide a JDK 17 download")?;
    let assets: Vec<AdoptiumAsset> = response
        .json()
        .await
        .context("Eclipse Adoptium returned invalid JDK metadata")?;
    let package = assets
        .first()
        .map(|asset| &asset.binary.package)
        .ok_or_else(|| anyhow!("Eclipse Adoptium returned no JDK 17 package for this platform"))?;
    validate_adoptium_download_url(&package.link)?;
    let expected = parse_sha256(&package.checksum)?;
    let temporary = temporary_directory(install_root, "jdk")?;
    let archive = temporary.join(format!("jdk.{}", platform.archive_type()));
    download_verified(client, &package.link, &expected, &archive).await?;
    let extraction = temporary.join("extracted");
    async_fs::create_dir_all(&extraction).await?;
    let archive_for_extract = archive.clone();
    let extraction_for_extract = extraction.clone();
    let format = platform.archive_type();
    tokio::task::spawn_blocking(move || {
        extract_archive(&archive_for_extract, &extraction_for_extract, format)
    })
    .await
    .context("JDK extraction task failed")??;
    let extracted_home = find_jdk_home(&extraction, 0)
        .ok_or_else(|| anyhow!("the downloaded JDK archive has an unexpected directory layout"))?;
    async_fs::rename(extracted_home, java_home)
        .await
        .context("could not install JDK 17 in the A-LEX toolchain directory")?;
    if !java_is_17(&java) {
        anyhow::bail!("the downloaded JDK did not start as Java 17");
    }
    Ok(())
}

fn adoptium_metadata_url(platform: OperatingSystem, base_url: &str) -> anyhow::Result<Url> {
    let mut url = Url::parse(base_url)?;
    url.query_pairs_mut()
        .append_pair("architecture", "x64")
        .append_pair("heap_size", "normal")
        .append_pair("image_type", "jdk")
        .append_pair("jvm_impl", "hotspot")
        .append_pair("os", platform.adoptium_os())
        .append_pair("vendor", "eclipse")
        .append_pair("archive_type", platform.archive_type());
    Ok(url)
}

fn java_is_17(java: &Path) -> bool {
    let Ok(output) = std::process::Command::new(java).arg("-version").output() else {
        return false;
    };
    output.status.success()
        && format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
        .contains("\"17.")
}

async fn ensure_gradle(
    client: &Client,
    install_root: &Path,
    gradle_home: &Path,
    java_home: &Path,
    cached_links: &mut Option<BuildToolLinks>,
) -> anyhow::Result<()> {
    let gradle = OperatingSystem::current()?.gradle(gradle_home);
    if gradle.is_file() && gradle_is_usable(&gradle, java_home) {
        crate::terminal::info("Using the cached Gradle 8.9 installation.");
        return Ok(());
    }

    crate::terminal::info("Preparing Gradle 8.9 (one-time download)...");
    let links = build_tool_links(client, cached_links).await?;
    if async_fs::try_exists(gradle_home).await? {
        async_fs::remove_dir_all(gradle_home).await?;
    }
    let temporary = temporary_directory(install_root, "gradle")?;
    let archive = temporary.join("gradle-8.9-bin.zip");
    download_verified(
        client,
        &links.gradle_archive_url,
        &parse_sha256(&links.gradle_sha256)?,
        &archive,
    )
    .await?;
    let extraction = temporary.join("extracted");
    async_fs::create_dir_all(&extraction).await?;
    let archive_for_extract = archive.clone();
    let extraction_for_extract = extraction.clone();
    tokio::task::spawn_blocking(move || {
        extract_archive(&archive_for_extract, &extraction_for_extract, "zip")
    })
    .await
    .context("Gradle extraction task failed")??;
    let extracted_home = extraction.join("gradle-8.9");
    if !extracted_home.join("bin").is_dir() {
        anyhow::bail!("the downloaded Gradle archive has an unexpected directory layout");
    }
    async_fs::rename(extracted_home, gradle_home)
        .await
        .context("could not install Gradle 8.9 in the A-LEX toolchain directory")?;
    set_executable(&gradle)?;
    Ok(())
}

async fn install_command_line_tools(
    client: &Client,
    platform: OperatingSystem,
    install_root: &Path,
    sdk_root: &Path,
    cached_links: &mut Option<BuildToolLinks>,
) -> anyhow::Result<()> {
    crate::terminal::info("Preparing Android command-line tools (one-time download)...");
    let links = build_tool_links(client, cached_links).await?;
    let response = client
        .get(&links.android_repository_url)
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .context("could not contact the official Android SDK repository")?
        .error_for_status()
        .context("the Android SDK repository returned an error")?;
    let content_length = response.content_length().unwrap_or(0);
    if content_length > 32 * 1024 * 1024 {
        anyhow::bail!("Android SDK repository metadata exceeded the size limit");
    }
    let xml = response
        .text()
        .await
        .context("could not read Android SDK repository metadata")?;
    if xml.len() > 32 * 1024 * 1024 {
        anyhow::bail!("Android SDK repository metadata exceeded the size limit");
    }
    let (url, checksum) = command_line_tools_package(&xml, platform)?;
    let temporary = temporary_directory(install_root, "android-tools")?;
    let archive = temporary.join("command-line-tools.zip");
    download_verified(client, &url, &checksum, &archive).await?;
    let extraction = temporary.join("extracted");
    async_fs::create_dir_all(&extraction).await?;
    let archive_for_extract = archive.clone();
    let extraction_for_extract = extraction.clone();
    tokio::task::spawn_blocking(move || {
        extract_archive(&archive_for_extract, &extraction_for_extract, "zip")
    })
    .await
    .context("Android command-line tools extraction task failed")??;
    let extracted_tools = extraction.join("cmdline-tools");
    let target = sdk_root.join("cmdline-tools").join("latest");
    if !extracted_tools.join("bin").is_dir() {
        anyhow::bail!("Android command-line tools archive has an unexpected directory layout");
    }
    async_fs::create_dir_all(target.parent().context("invalid SDK tools path")?).await?;
    if async_fs::try_exists(&target).await? {
        async_fs::remove_dir_all(&target).await?;
    }
    async_fs::rename(extracted_tools, target)
        .await
        .context("could not install Android command-line tools")?;
    set_executable(&platform.sdkmanager(sdk_root))?;
    Ok(())
}

async fn build_tool_links(
    client: &Client,
    cached_links: &mut Option<BuildToolLinks>,
) -> anyhow::Result<BuildToolLinks> {
    if let Some(links) = cached_links {
        return Ok(links.clone());
    }

    let mut response = client
        .get(BUILD_TOOL_LINKS_URL)
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .context("could not fetch the build-tool download links from the A-LEX GitHub repository")?
        .error_for_status()
        .context("the A-LEX GitHub build-tool links returned an error")?;
    if response
        .content_length()
        .is_some_and(|length| length > MAX_BUILD_TOOL_LINKS_BYTES as u64)
    {
        anyhow::bail!("the A-LEX GitHub build-tool links exceeded the size limit");
    }
    if response.url().scheme() != "https"
        || response.url().host_str() != Some("raw.githubusercontent.com")
    {
        anyhow::bail!("the build-tool links did not come from the A-LEX GitHub repository");
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if bytes.len().saturating_add(chunk.len()) > MAX_BUILD_TOOL_LINKS_BYTES {
            anyhow::bail!("the A-LEX GitHub build-tool links exceeded the size limit");
        }
        bytes.extend_from_slice(&chunk);
    }
    let links: BuildToolLinks = serde_json::from_slice(&bytes)
        .context("the A-LEX GitHub build-tool links were not valid JSON")?;
    validate_build_tool_links(&links)?;
    *cached_links = Some(links.clone());
    Ok(links)
}

fn validate_build_tool_links(links: &BuildToolLinks) -> anyhow::Result<()> {
    if links.manifest_version != 1 {
        anyhow::bail!("unsupported A-LEX build-tool links version");
    }
    validate_adoptium_metadata_url(&links.jdk_metadata_url)?;
    validate_https_url(&links.gradle_archive_url)?;
    let gradle_url =
        Url::parse(&links.gradle_archive_url).context("Gradle archive URL is invalid")?;
    if gradle_url.username() != "" || gradle_url.password().is_some() || gradle_url.port().is_some()
    {
        anyhow::bail!("Gradle archive URL must not contain credentials or a custom port");
    }
    parse_sha256(&links.gradle_sha256)?;
    let android_repository = Url::parse(&links.android_repository_url)
        .context("Android SDK repository URL is invalid")?;
    if android_repository.scheme() != "https"
        || android_repository.host_str() != Some("dl.google.com")
        || !android_repository
            .path()
            .starts_with("/android/repository/")
        || android_repository.username() != ""
        || android_repository.password().is_some()
        || android_repository.port().is_some()
    {
        anyhow::bail!("Android SDK repository URL must point to the official Google repository");
    }
    Ok(())
}

fn validate_adoptium_metadata_url(value: &str) -> anyhow::Result<()> {
    let url = Url::parse(value).context("Eclipse Adoptium metadata URL is invalid")?;
    if url.scheme() != "https"
        || url.host_str() != Some("api.adoptium.net")
        || !url.path().starts_with("/v3/assets/")
        || url.username() != ""
        || url.password().is_some()
        || url.port().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        anyhow::bail!("JDK metadata URL must point to the official Eclipse Adoptium API");
    }
    Ok(())
}

fn set_executable(path: &Path) -> anyhow::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = std_fs::metadata(path)?.permissions();
        permissions.set_mode(permissions.mode() | 0o111);
        std_fs::set_permissions(path, permissions)?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn command_line_tools_package(
    xml: &str,
    platform: OperatingSystem,
) -> anyhow::Result<(String, Checksum)> {
    let document = roxmltree::Document::parse(xml)
        .context("Android SDK repository metadata is invalid XML")?;
    let package = document
        .descendants()
        .find(|node| {
            node.has_tag_name("remotePackage")
                && node.attribute("path") == Some("cmdline-tools;latest")
        })
        .ok_or_else(|| anyhow!("Android SDK repository did not list current command-line tools"))?;
    for archive in package
        .children()
        .filter(|node| node.has_tag_name("archives"))
    {
        for candidate in archive
            .children()
            .filter(|node| node.has_tag_name("archive"))
        {
            let host_os = child_text(candidate, "host-os");
            if host_os != Some(platform.sdk_host_os()) {
                continue;
            }
            let Some(complete) = candidate
                .children()
                .find(|node| node.has_tag_name("complete"))
            else {
                continue;
            };
            let Some(path) = child_text(complete, "url") else {
                continue;
            };
            let checksum_node = complete
                .children()
                .find(|node| node.has_tag_name("checksum"));
            let Some(checksum_node) = checksum_node else {
                continue;
            };
            let value = checksum_node.text().unwrap_or_default().trim().to_owned();
            let checksum = match (checksum_node.attribute("type"), value.len()) {
                (Some("sha1"), 40) | (None, 40) if is_hex_digest(&value, 40) => {
                    Checksum::Sha1(value.to_ascii_lowercase())
                }
                (Some("sha256"), 64) | (None, 64) if is_hex_digest(&value, 64) => {
                    Checksum::Sha256(value.to_ascii_lowercase())
                }
                _ => continue,
            };
            let url = if path.starts_with("https://") {
                validate_google_download_url(path)?;
                path.to_owned()
            } else {
                if path.contains("..") || path.starts_with('/') {
                    anyhow::bail!("Android SDK metadata returned an unsafe download path");
                }
                format!("https://dl.google.com/android/repository/{path}")
            };
            return Ok((url, checksum));
        }
    }
    anyhow::bail!(
        "Android SDK repository has no command-line tools package for {}",
        platform.sdk_host_os()
    )
}

fn child_text<'a>(node: roxmltree::Node<'a, 'a>, name: &str) -> Option<&'a str> {
    node.children()
        .find(|child| child.has_tag_name(name))
        .and_then(|child| child.text())
        .map(str::trim)
}

fn validate_google_download_url(value: &str) -> anyhow::Result<()> {
    let url = Url::parse(value).context("Android SDK metadata returned an invalid URL")?;
    if url.scheme() != "https" || url.host_str() != Some("dl.google.com") {
        anyhow::bail!("Android SDK metadata returned a download outside dl.google.com");
    }
    Ok(())
}

fn validate_https_url(value: &str) -> anyhow::Result<()> {
    let url = Url::parse(value).context("toolchain provider returned an invalid URL")?;
    if url.scheme() != "https" || url.host_str().is_none() {
        anyhow::bail!("toolchain downloads must use HTTPS");
    }
    Ok(())
}

fn validate_adoptium_download_url(value: &str) -> anyhow::Result<()> {
    let url = Url::parse(value).context("Eclipse Adoptium returned an invalid download URL")?;
    if url.scheme() != "https"
        || url.host_str() != Some("github.com")
        || !url
            .path()
            .starts_with("/adoptium/temurin17-binaries/releases/download/")
    {
        anyhow::bail!("Eclipse Adoptium returned a download outside its official JDK releases");
    }
    Ok(())
}

fn is_hex_digest(value: &str, length: usize) -> bool {
    value.len() == length && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn parse_sha256(value: &str) -> anyhow::Result<Checksum> {
    if !is_hex_digest(value, 64) {
        anyhow::bail!("toolchain provider returned an invalid SHA-256 checksum");
    }
    Ok(Checksum::Sha256(value.to_ascii_lowercase()))
}

fn temporary_directory(root: &Path, label: &str) -> anyhow::Result<TemporaryDirectory> {
    let mut random = [0u8; 8];
    getrandom::fill(&mut random)
        .map_err(|error| anyhow!("could not create temporary toolchain directory: {error}"))?;
    let suffix = random
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let directory = root.join(format!(".{label}-{}-{suffix}", std::process::id()));
    std_fs::create_dir_all(&directory)?;
    Ok(TemporaryDirectory(directory))
}

async fn download_verified(
    client: &Client,
    url: &str,
    expected: &Checksum,
    destination: &Path,
) -> anyhow::Result<()> {
    validate_https_url(url)?;
    let download_name = destination
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("toolchain archive");
    crate::terminal::info(format!("Downloading {download_name}..."));
    let mut response = client
        .get(url)
        .timeout(Duration::from_secs(30 * 60))
        .send()
        .await
        .with_context(|| format!("could not download {}", destination.display()))?
        .error_for_status()
        .with_context(|| format!("download failed for {}", destination.display()))?;
    if response
        .content_length()
        .is_some_and(|size| size > MAX_ARCHIVE_BYTES)
    {
        anyhow::bail!("toolchain archive exceeds the 2 GB size limit");
    }
    let mut file = async_fs::File::create(destination).await?;
    let mut sha1 = Sha1::new();
    let mut sha256 = Sha256::new();
    let mut progress = crate::terminal::DownloadProgress::new(response.content_length());
    let mut downloaded = 0u64;
    while let Some(chunk) = response.chunk().await? {
        downloaded = downloaded
            .checked_add(chunk.len() as u64)
            .ok_or_else(|| anyhow!("toolchain download size overflowed"))?;
        if downloaded > MAX_ARCHIVE_BYTES {
            anyhow::bail!("toolchain archive exceeds the 2 GB size limit");
        }
        progress.update(chunk.len());
        sha1.update(&chunk);
        sha256.update(&chunk);
        file.write_all(&chunk).await?;
    }
    progress.finish();
    file.flush().await?;
    drop(file);
    let actual = match expected {
        Checksum::Sha1(_) => format!("{:x}", sha1.finalize()),
        Checksum::Sha256(_) => format!("{:x}", sha256.finalize()),
    };
    let expected_value = match expected {
        Checksum::Sha1(value) | Checksum::Sha256(value) => value,
    };
    if actual != expected_value.as_str() {
        let _ = async_fs::remove_file(destination).await;
        anyhow::bail!(
            "toolchain checksum verification failed for {}; delete the partial download and retry",
            destination.display()
        );
    }
    Ok(())
}

fn extract_archive(archive: &Path, destination: &Path, format: &str) -> anyhow::Result<()> {
    match format {
        "zip" => extract_zip(archive, destination),
        "tar.gz" => {
            let input = File::open(archive)?;
            let decoder = flate2::read::GzDecoder::new(input);
            tar::Archive::new(decoder)
                .unpack(destination)
                .context("could not unpack the JDK archive")
        }
        _ => anyhow::bail!("unsupported toolchain archive format"),
    }
}

fn extract_zip(archive_path: &Path, destination: &Path) -> anyhow::Result<()> {
    let mut archive = ZipArchive::new(File::open(archive_path)?)
        .context("toolchain download is not a valid ZIP archive")?;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        if entry
            .unix_mode()
            .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            anyhow::bail!("toolchain ZIP contains a symbolic link");
        }
        let relative = entry
            .enclosed_name()
            .ok_or_else(|| anyhow!("toolchain ZIP contains an unsafe path"))?
            .to_owned();
        let path = destination.join(relative);
        if entry.is_dir() {
            std_fs::create_dir_all(&path)?;
            continue;
        }
        if let Some(parent) = path.parent() {
            std_fs::create_dir_all(parent)?;
        }
        let mut output = File::create(&path)?;
        io::copy(&mut entry, &mut output)?;
        output.flush()?;
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            std_fs::set_permissions(&path, std_fs::Permissions::from_mode(mode & 0o777))?;
        }
    }
    Ok(())
}

fn find_jdk_home(directory: &Path, depth: usize) -> Option<PathBuf> {
    if depth > 6 {
        return None;
    }
    for home in [
        directory.to_path_buf(),
        directory.join("Contents").join("Home"),
    ] {
        if home
            .join("bin")
            .join(if cfg!(windows) { "java.exe" } else { "java" })
            .is_file()
        {
            return Some(home);
        }
    }
    for entry in std_fs::read_dir(directory).ok()? {
        let entry = entry.ok()?;
        if entry.file_type().ok()?.is_dir() {
            if let Some(home) = find_jdk_home(&entry.path(), depth + 1) {
                return Some(home);
            }
        }
    }
    None
}

async fn ensure_android_packages(
    toolchain: &Toolchain,
    sdkmanager: &Path,
    android_cli: &Path,
) -> anyhow::Result<()> {
    if android_packages_present(toolchain) {
        crate::terminal::info("Using cached Android SDK platform 35 and build-tools 35.0.0.");
        return Ok(());
    }
    if !std::io::stdin().is_terminal() {
        anyhow::bail!(
            "Android SDK setup needs an interactive terminal so you can review and accept Google's SDK licenses; run `alex build` from a terminal"
        );
    }

    crate::terminal::info(
        "The first APK build needs Android SDK platform 35 and build-tools 35.0.0. \
         The Android SDK license will be shown for your explicit acceptance.",
    );
    if android_cli.is_file() {
        let mut args = vec![
            format!("--sdk={}", toolchain.sdk_root.display()),
            "sdk".into(),
            "install".into(),
        ];
        args.extend(
            ANDROID_PACKAGE_PATHS
                .iter()
                .map(|package| (*package).to_owned()),
        );
        run_android_cli(toolchain, android_cli, &args)
            .await
            .context("could not install Android SDK platform 35 and build-tools 35.0.0")?;
    } else {
        run_sdkmanager(
            toolchain,
            sdkmanager,
            &[
                format!("--sdk_root={}", toolchain.sdk_root.display()),
                "--licenses".into(),
            ],
        )
        .await
        .context("Android SDK license review was not completed")?;
        let package_file = toolchain.sdk_root.join("alex-sdk-packages.txt");
        async_fs::write(&package_file, LEGACY_ANDROID_PACKAGE_FILE)
            .await
            .context("could not prepare the Android SDK package list")?;
        let install_result = run_sdkmanager(
            toolchain,
            sdkmanager,
            &[
                format!("--sdk_root={}", toolchain.sdk_root.display()),
                format!("--package_file={}", package_file.display()),
            ],
        )
        .await;
        if let Err(error) = async_fs::remove_file(&package_file).await {
            if install_result.is_ok() || error.kind() != std::io::ErrorKind::NotFound {
                return Err(error)
                    .context("could not remove the temporary Android SDK package list");
            }
        }
        install_result
            .context("could not install Android SDK platform 35 and build-tools 35.0.0")?;
    }
    if !android_packages_present(toolchain) {
        anyhow::bail!("Android SDK installation finished without all required build components");
    }
    Ok(())
}

fn android_packages_present(toolchain: &Toolchain) -> bool {
    android_sdk_packages_present(&toolchain.sdk_root, &toolchain.apksigner)
}

fn android_sdk_packages_present(sdk_root: &Path, apksigner: &Path) -> bool {
    let build_tools = sdk_root.join("build-tools/35.0.0");
    let executable = |name: &str| {
        if cfg!(windows) {
            format!("{name}.exe")
        } else {
            name.to_owned()
        }
    };
    sdk_root.join("platforms/android-35/android.jar").is_file()
        && sdk_root
            .join("platform-tools")
            .join(executable("adb"))
            .is_file()
        && build_tools.join(executable("aapt2")).is_file()
        && build_tools.join(executable("zipalign")).is_file()
        && apksigner.is_file()
}

async fn run_android_cli(
    toolchain: &Toolchain,
    android_cli: &Path,
    args: &[String],
) -> anyhow::Result<()> {
    let mut command = if cfg!(windows) {
        let mut command = Command::new("cmd");
        command.arg("/C").arg(android_cli);
        command
    } else {
        Command::new(android_cli)
    };
    command.args(args);
    toolchain.configure_command(&mut command)?;
    let status = crate::terminal::run_logged_command(command, "Android SDK installer").await?;
    if !status.success() {
        anyhow::bail!("Android CLI exited with status {status}");
    }
    Ok(())
}

async fn run_sdkmanager(
    toolchain: &Toolchain,
    sdkmanager: &Path,
    args: &[String],
) -> anyhow::Result<()> {
    let mut command = if cfg!(windows) {
        let mut command = Command::new("cmd");
        command.arg("/C").arg(sdkmanager);
        command
    } else {
        Command::new(sdkmanager)
    };
    command.args(args);
    toolchain.configure_command(&mut command)?;
    let status = crate::terminal::run_logged_command(command, "Android SDK manager").await?;
    if !status.success() {
        anyhow::bail!("Android SDK manager exited with status {status}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_in_build_tool_links_use_valid_official_sources() {
        let links: BuildToolLinks =
            serde_json::from_str(include_str!("../build-tool-links.json")).unwrap();
        validate_build_tool_links(&links).unwrap();
    }

    #[test]
    fn build_tool_links_reject_untrusted_download_sources() {
        let mut links: BuildToolLinks =
            serde_json::from_str(include_str!("../build-tool-links.json")).unwrap();
        links.jdk_metadata_url = "https://example.com/jdk".to_owned();
        assert!(validate_build_tool_links(&links).is_err());
    }

    #[test]
    fn modern_android_sdk_package_paths_use_slashes() {
        assert_eq!(
            ANDROID_PACKAGE_PATHS,
            [
                "platforms/android-35",
                "build-tools/35.0.0",
                "platform-tools"
            ]
        );
        assert!(LEGACY_ANDROID_PACKAGE_FILE.contains("platforms;android-35"));
    }

    #[test]
    fn incomplete_android_sdk_install_is_not_treated_as_ready() {
        let root = temporary_directory(&env::temp_dir(), "android-sdk-check").unwrap();
        let sdk = root.join("sdk");
        let build_tools = sdk.join("build-tools/35.0.0");
        let platform = sdk.join("platforms/android-35");
        let platform_tools = sdk.join("platform-tools");
        std_fs::create_dir_all(&build_tools).unwrap();
        std_fs::create_dir_all(&platform).unwrap();
        std_fs::create_dir_all(&platform_tools).unwrap();
        for path in [
            platform.join("android.jar"),
            platform_tools.join(executable_name("adb")),
            build_tools.join(executable_name("aapt2")),
            build_tools.join(executable_name("zipalign")),
            build_tools.join(if cfg!(windows) {
                "apksigner.bat"
            } else {
                "apksigner"
            }),
        ] {
            File::create(path).unwrap();
        }
        let toolchain = Toolchain {
            keytool: root.join("keytool"),
            gradle: root.join("gradle"),
            sdk_root: sdk,
            apksigner: build_tools.join(if cfg!(windows) {
                "apksigner.bat"
            } else {
                "apksigner"
            }),
            java_home: root.join("java"),
        };
        assert!(android_packages_present(&toolchain));
        std_fs::remove_file(
            toolchain
                .sdk_root
                .join("platform-tools")
                .join(executable_name("adb")),
        )
        .unwrap();
        assert!(!android_packages_present(&toolchain));
    }

    #[test]
    fn command_line_tools_select_matching_platform_archive_and_checksum() {
        let xml = r#"
            <repository>
              <remotePackage path="cmdline-tools;latest">
                <archives>
                  <archive>
                    <host-os>linux</host-os>
                    <complete>
                      <url>commandlinetools-linux-123_latest.zip</url>
                      <checksum type="sha1">0123456789012345678901234567890123456789</checksum>
                    </complete>
                  </archive>
                  <archive>
                    <host-os>windows</host-os>
                    <complete>
                      <url>commandlinetools-win-123_latest.zip</url>
                      <checksum type="sha256">0123456789012345678901234567890123456789012345678901234567890123</checksum>
                    </complete>
                  </archive>
                </archives>
              </remotePackage>
            </repository>
        "#;
        let (url, checksum) = command_line_tools_package(xml, OperatingSystem::Windows).unwrap();
        assert_eq!(
            url,
            "https://dl.google.com/android/repository/commandlinetools-win-123_latest.zip"
        );
        assert!(matches!(checksum, Checksum::Sha256(_)));
    }

    #[test]
    fn command_line_tools_accept_official_repository_checksum_without_type_attribute() {
        let xml = r#"
            <sdk:sdk-repository xmlns:sdk="http://schemas.android.com/sdk/android/repo/repository2/01">
              <remotePackage path="cmdline-tools;latest">
                <archives>
                  <archive>
                    <complete>
                      <checksum>967ec3b35648fec8bb5720e2745b04073767a1ce</checksum>
                      <url>commandlinetools-win-17093898_latest.zip</url>
                    </complete>
                    <host-os>windows</host-os>
                  </archive>
                </archives>
              </remotePackage>
            </sdk:sdk-repository>
        "#;
        let (url, checksum) = command_line_tools_package(xml, OperatingSystem::Windows).unwrap();
        assert_eq!(
            url,
            "https://dl.google.com/android/repository/commandlinetools-win-17093898_latest.zip"
        );
        assert!(
            matches!(checksum, Checksum::Sha1(value) if value == "967ec3b35648fec8bb5720e2745b04073767a1ce")
        );
    }

    #[test]
    fn jdk_home_is_found_in_archive_directory_layout() {
        let root = temporary_directory(&env::temp_dir(), "jdk-layout").unwrap();
        let jdk = root.join("jdk-17").join("Contents").join("Home");
        std_fs::create_dir_all(jdk.join("bin")).unwrap();
        File::create(
            jdk.join("bin")
                .join(if cfg!(windows) { "java.exe" } else { "java" }),
        )
        .unwrap();
        assert_eq!(find_jdk_home(&root, 0), Some(jdk));
    }

    fn executable_name(name: &str) -> String {
        if cfg!(windows) {
            format!("{name}.exe")
        } else {
            name.to_owned()
        }
    }
}
