use super::*;
use std::{collections::HashMap, io::Read};
use tokio::{
    fs::{self, OpenOptions},
    io::copy,
    process::Command,
};
use zip::ZipArchive;

const MAX_BUILD_INPUT_BYTES: u64 = 100 * 1024 * 1024;
const LEGACY_KEYSTORE_PASSWORD: &str = "alex2026";

#[derive(Deserialize)]
pub(super) struct BuildMetadata {
    pub(super) name: String,
    pub(super) package: String,
    pub(super) url: String,
    pub(super) config_json: Value,
    pub(super) github_token: Option<String>,
    #[serde(default)]
    pub(super) site_defaults_warning: Option<String>,
}

pub(super) struct BuildInputs {
    pub(super) metadata: BuildMetadata,
    pub(super) files: HashMap<String, Vec<u8>>,
}

pub(super) async fn build(
    app_id: &str,
    archive: Vec<u8>,
    output: Option<PathBuf>,
    platform: BuildPlatform,
    project_only: bool,
    run_on_emulator: bool,
) -> anyhow::Result<()> {
    validate_app_id(app_id)?;
    let inputs = tokio::task::spawn_blocking(move || parse_build_inputs(&archive))
        .await
        .context("build input extraction task failed")??;
    validate_metadata(&inputs.metadata)?;
    if let Some(warning) = inputs.metadata.site_defaults_warning.as_deref() {
        terminal::warning(warning);
    }
    if run_on_emulator && platform != BuildPlatform::Android {
        anyhow::bail!("--emulator is only available when building for Android");
    }
    if platform == BuildPlatform::Ios {
        return crate::local_ios::build(app_id, &inputs, output, project_only).await;
    }
    if project_only {
        anyhow::bail!("--project-only is available only with --platform ios");
    }
    let current_dir = env::current_dir()?;
    let output =
        output.unwrap_or_else(|| PathBuf::from(default_apk_filename(&inputs.metadata.name)));
    if output.extension().and_then(|extension| extension.to_str()) != Some("apk") {
        anyhow::bail!("APK output path must have the .apk extension");
    }
    let output = if output.is_absolute() {
        output
    } else {
        current_dir.join(output)
    };

    let root = current_dir.join(".alex");
    let project = root.join("projects").join(app_id);
    if output.starts_with(&root) {
        anyhow::bail!("APK output path must be outside the local .alex directory");
    }
    match fs::symlink_metadata(&output).await {
        Ok(_) => {
            anyhow::bail!(
                "{} already exists; choose another --output path",
                output.display()
            )
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(error)
                .with_context(|| format!("could not inspect APK output {}", output.display()));
        }
    }
    let toolchain = toolchain::ensure().await?;
    let keystore = root
        .join("keystores")
        .join(format!("{}.jks", inputs.metadata.package));
    let keystore_password_file = keystore.with_extension("password");
    let input_dir = project.join(".build-inputs");
    if fs::try_exists(&project).await? {
        fs::remove_dir_all(&project).await?;
    }
    fs::create_dir_all(&input_dir).await?;

    prepare_offline_site(&inputs, &project).await?;
    write_input_files(&inputs, &input_dir, &project).await?;
    project_generation::render_android_project(
        &project,
        &inputs.metadata.name,
        &inputs.metadata.package,
        &inputs.metadata.url,
        inputs.metadata.config_json.clone(),
    )
    .await?;
    project_generation::copy_customization_media_from_dir(
        &inputs.metadata.config_json,
        &input_dir,
        &project,
    )
    .await?;
    fs::remove_dir_all(&input_dir).await?;
    let icon = inputs.files.get("icon.png").map(Vec::as_slice);
    project_generation::generate_android_icons(None, icon, &project).await?;

    if let Some(parent) = keystore.parent() {
        fs::create_dir_all(parent).await?;
    }
    let keystore_password =
        load_or_create_keystore_password(&keystore, &keystore_password_file).await?;
    if !fs::try_exists(&keystore).await? {
        terminal::info("Creating local signing keystore...");
        run_command(
            &toolchain.keytool,
            &[
                "-genkeypair",
                "-v",
                "-keystore",
                keystore.to_str().unwrap_or_default(),
                "-alias",
                "alex",
                "-storepass:env",
                "ALEX_KEYSTORE_PASSWORD",
                "-keypass:env",
                "ALEX_KEYSTORE_PASSWORD",
                "-keyalg",
                "RSA",
                "-keysize",
                "2048",
                "-validity",
                "10950",
                "-dname",
                "CN=A-LEX,OU=Apps,O=A-LEX,L=Unknown,ST=Unknown,C=US",
            ],
            None,
            &toolchain,
            Some(("ALEX_KEYSTORE_PASSWORD", &keystore_password)),
        )
        .await
        .context("keytool failed while generating the local signing keystore")?;
    }

    terminal::info("Generating Gradle wrapper...");
    run_command(
        &toolchain.gradle,
        &["wrapper", "--gradle-version", "8.9"],
        Some(&project),
        &toolchain,
        Some(("ALEX_KEYSTORE_PASSWORD", &keystore_password)),
    )
    .await
    .context("could not generate the Gradle wrapper")?;
    terminal::info("Building and signing the APK locally...");
    let wrapper = if cfg!(windows) {
        "gradlew.bat"
    } else {
        "./gradlew"
    };
    run_command(
        FsPath::new(wrapper),
        &["--no-daemon", "assembleRelease"],
        Some(&project),
        &toolchain,
        Some(("ALEX_KEYSTORE_PASSWORD", &keystore_password)),
    )
    .await
    .context("local Gradle release build failed")?;

    let generated = project.join("app/build/outputs/apk/release/app-release.apk");
    if !fs::try_exists(&generated).await? {
        anyhow::bail!("Gradle did not produce an APK");
    }
    verify_apk_signature(&generated, &toolchain).await?;
    if let Some(parent) = output.parent().filter(|path| !path.as_os_str().is_empty()) {
        fs::create_dir_all(parent).await?;
    }
    let mut destination = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&output)
        .await
        .with_context(|| format!("could not create APK at {}", output.display()))?;
    let mut source = fs::File::open(&generated).await?;
    copy(&mut source, &mut destination).await?;
    terminal::artifact_saved("APK", &output);
    if run_on_emulator {
        match crate::android_emulator::install_and_launch(
            &toolchain,
            &output,
            &inputs.metadata.package,
        )
        .await
        {
            Ok(crate::android_emulator::EmulatorResult::Launched(serial)) => {
                terminal::info(format!(
                    "Installed and opened the app on Android emulator {serial}."
                ));
            }
            Ok(crate::android_emulator::EmulatorResult::Unavailable) => {
                terminal::warning(format!(
                    "The APK was built at {}, but no Android emulator is available. Install Android Emulator and create a device in Android Studio's Device Manager, then retry with --emulator (or --view). Emulator setup is optional.",
                    output.display()
                ));
            }
            Err(error) => {
                terminal::warning(format!(
                    "The APK was built at {}, but emulator testing could not start: {error:#}. Emulator setup is optional; the APK is ready to install manually.",
                    output.display()
                ));
            }
        }
    }
    terminal::info(format!(
        "Generated project and signing keystore remain on this computer under {}.",
        root.display()
    ));
    Ok(())
}

fn default_apk_filename(app_name: &str) -> String {
    let sanitized = app_name
        .trim()
        .chars()
        .map(|character| {
            if character.is_control() || "<>:\"/\\|?*".contains(character) {
                '-'
            } else {
                character
            }
        })
        .collect::<String>();
    let stem = sanitized
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(|character| matches!(character, ' ' | '.'))
        .to_owned();
    let stem = if stem.is_empty() { "App" } else { &stem };
    let device_name = stem
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let numbered_device_name = ["COM", "LPT"].iter().any(|prefix| {
        device_name
            .strip_prefix(prefix)
            .and_then(|number| number.parse::<u8>().ok())
            .is_some_and(|number| (1..=9).contains(&number))
    });
    let stem =
        if numbered_device_name || matches!(device_name.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
            format!("_{stem}")
        } else {
            stem.to_owned()
        };
    format!("{stem}.apk")
}

fn parse_build_inputs(bytes: &[u8]) -> anyhow::Result<BuildInputs> {
    if bytes.len() as u64 > MAX_BUILD_INPUT_BYTES {
        anyhow::bail!("build inputs exceed the 100 MB safety limit");
    }
    let mut archive = ZipArchive::new(std::io::Cursor::new(bytes))
        .context("API returned invalid build inputs")?;
    let mut total = 0u64;
    let mut files = HashMap::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        if entry.is_dir() {
            continue;
        }
        if entry
            .unix_mode()
            .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            anyhow::bail!("build input archive contains a symbolic link");
        }
        let path = entry
            .enclosed_name()
            .ok_or_else(|| anyhow!("build input archive contains an unsafe path"))?
            .to_str()
            .ok_or_else(|| anyhow!("build input archive path is not UTF-8"))?
            .replace('\\', "/");
        if !allowed_input_path(&path) {
            anyhow::bail!("build input archive contains an unexpected file");
        }
        let size = entry.size();
        if size > MAX_BUILD_INPUT_BYTES - total {
            anyhow::bail!("build inputs exceed the 100 MB safety limit");
        }
        total += size;
        let mut contents = Vec::new();
        (&mut entry).take(size + 1).read_to_end(&mut contents)?;
        if contents.len() as u64 != size {
            anyhow::bail!("build input archive contains an invalid file size");
        }
        if files.insert(path, contents).is_some() {
            anyhow::bail!("build input archive contains duplicate paths");
        }
    }
    let metadata = files
        .remove("build-input.json")
        .ok_or_else(|| anyhow!("build input archive omitted app configuration"))?;
    let metadata =
        serde_json::from_slice(&metadata).context("build input app configuration is invalid")?;
    Ok(BuildInputs { metadata, files })
}

fn allowed_input_path(path: &str) -> bool {
    matches!(
        path,
        "build-input.json" | "icon.png" | "offline-site.zip" | "google-services.json"
    ) || matches!(
        path,
        "customization/splash.png"
            | "customization/site-logo.png"
            | "customization/site-hero.png"
            | "customization/onboarding-background.png"
            | "customization/slide-0.png"
            | "customization/slide-1.png"
            | "customization/slide-2.png"
            | "customization/slide-3.png"
            | "customization/slide-4.png"
    )
}

fn validate_app_id(id: &str) -> anyhow::Result<()> {
    if id.len() != 36
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
    {
        anyhow::bail!("app ID is invalid");
    }
    Ok(())
}

fn validate_metadata(metadata: &BuildMetadata) -> anyhow::Result<()> {
    if metadata.name.trim().is_empty()
        || metadata.name.len() > 100
        || metadata.name.chars().any(char::is_control)
    {
        anyhow::bail!("server returned an invalid app name");
    }
    if metadata.package.len() > 255
        || metadata.package.split('.').count() < 2
        || !metadata.package.split('.').all(|part| {
            !part.is_empty()
                && part
                    .chars()
                    .next()
                    .is_some_and(|character| character.is_ascii_alphabetic())
                && part
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        })
    {
        anyhow::bail!("server returned an invalid Android package identifier");
    }
    let url = reqwest::Url::parse(&metadata.url).context("server returned an invalid app URL")?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        anyhow::bail!("server returned an invalid app URL");
    }
    if !metadata.config_json.is_object() {
        anyhow::bail!("server returned invalid app configuration");
    }
    offline_utils::validate_offline_config(&metadata.config_json)?;
    Ok(())
}

async fn write_input_files(
    inputs: &BuildInputs,
    input_dir: &FsPath,
    project: &FsPath,
) -> anyhow::Result<()> {
    for (name, bytes) in &inputs.files {
        match name.as_str() {
            "build-input.json" => {}
            "icon.png" | "offline-site.zip" => {}
            "google-services.json" => {
                let path = project.join("app/google-services.json");
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent).await?;
                }
                fs::write(&path, bytes).await?;
            }
            _ => {
                let destination = input_dir.join(name);
                if let Some(parent) = destination.parent() {
                    fs::create_dir_all(parent).await?;
                }
                fs::write(destination, bytes).await?;
            }
        }
    }
    Ok(())
}

async fn load_or_create_keystore_password(
    keystore: &FsPath,
    password_file: &FsPath,
) -> anyhow::Result<String> {
    match fs::read_to_string(password_file).await {
        Ok(password) if !password.trim().is_empty() => Ok(password.trim().to_owned()),
        Ok(_) => anyhow::bail!("local signing-key password file is empty"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let password = if fs::try_exists(keystore).await? {
                LEGACY_KEYSTORE_PASSWORD.to_owned()
            } else {
                generate_keystore_password()?
            };
            fs::write(password_file, &password).await?;
            Ok(password)
        }
        Err(error) => Err(error).context("could not read local signing-key password"),
    }
}

fn generate_keystore_password() -> anyhow::Result<String> {
    let mut random = [0u8; 32];
    getrandom::fill(&mut random)
        .map_err(|error| anyhow!("could not generate a secure signing-key password: {error}"))?;
    let digits = b"0123456789abcdef";
    let mut password = String::with_capacity(random.len() * 2);
    for byte in random {
        password.push(digits[(byte >> 4) as usize] as char);
        password.push(digits[(byte & 0x0f) as usize] as char);
    }
    Ok(password)
}

async fn prepare_offline_site(inputs: &BuildInputs, project: &FsPath) -> anyhow::Result<()> {
    let settings = inputs
        .metadata
        .config_json
        .get("offline")
        .unwrap_or(&Value::Null);
    let source = settings
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or("fallback");
    let directory = settings
        .get("directory")
        .and_then(Value::as_str)
        .unwrap_or("");
    let destination = project.join("app/src/main/assets/offline-site");
    match source {
        "github" => {
            let repository = settings
                .get("repository")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("GitHub repository URL is missing"))?;
            let branch = settings
                .get("branch")
                .and_then(Value::as_str)
                .filter(|branch| !branch.trim().is_empty())
                .unwrap_or("main");
            terminal::info("Fetching offline website from GitHub...");
            let archive = offline_utils::fetch_github_archive(
                repository,
                branch,
                inputs.metadata.github_token.as_deref(),
            )
            .await?;
            let destination = destination.clone();
            let directory = directory.to_owned();
            tokio::task::spawn_blocking(move || {
                offline_utils::extract_offline_archive(&archive, &destination, &directory, true)
            })
            .await
            .context("offline site extraction task failed")??;
        }
        "upload" => {
            let archive = inputs
                .files
                .get("offline-site.zip")
                .ok_or_else(|| anyhow!("offline site ZIP is missing from build inputs"))?
                .clone();
            let destination = destination.clone();
            let directory = directory.to_owned();
            tokio::task::spawn_blocking(move || {
                offline_utils::extract_offline_archive(&archive, &destination, &directory, false)
            })
            .await
            .context("offline site extraction task failed")??;
        }
        "fallback" => {
            offline_utils::write_offline_fallback(&inputs.metadata.config_json, &destination)
                .await?
        }
        _ => anyhow::bail!("unsupported offline website source"),
    }
    Ok(())
}

async fn verify_apk_signature(
    apk: &FsPath,
    toolchain: &toolchain::Toolchain,
) -> anyhow::Result<()> {
    let apk = apk
        .to_str()
        .context("APK output path contains characters Gradle cannot read")?;
    run_command(
        &toolchain.apksigner,
        &["verify", apk],
        None,
        toolchain,
        None,
    )
    .await
    .context("APK signature verification failed")?;
    Ok(())
}

async fn run_command(
    program: &FsPath,
    args: &[&str],
    cwd: Option<&FsPath>,
    toolchain: &toolchain::Toolchain,
    environment: Option<(&str, &str)>,
) -> anyhow::Result<()> {
    let mut command = if cfg!(windows) {
        let mut command = Command::new("cmd");
        command.arg("/C").arg(program);
        command
    } else {
        Command::new(program)
    };
    command.args(args);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    if let Some((key, value)) = environment {
        command.env(key, value);
    }
    toolchain.configure_command(&mut command)?;
    let status = terminal::run_logged_command(command, &program.display().to_string()).await?;
    if !status.success() {
        anyhow::bail!("{} exited with status {status}", program.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::Write,
        time::{SystemTime, UNIX_EPOCH},
    };
    use zip::{ZipWriter, write::SimpleFileOptions};

    fn temp_path(label: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        env::temp_dir().join(format!("alex-{label}-{}-{stamp}", std::process::id()))
    }

    fn test_inputs() -> Vec<u8> {
        let mut writer = ZipWriter::new(std::io::Cursor::new(Vec::new()));
        writer
            .start_file("build-input.json", SimpleFileOptions::default())
            .unwrap();
        writer
            .write_all(
                br#"{"name":"Sample","package":"com.example.sample","url":"https://example.com","config_json":{"offline":{"source":"fallback"}}}"#,
            )
            .unwrap();
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn build_inputs_reject_traversal_and_unexpected_files() {
        let mut writer = ZipWriter::new(std::io::Cursor::new(Vec::new()));
        writer
            .start_file("../outside", SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"no").unwrap();
        let unsafe_archive = writer.finish().unwrap().into_inner();
        assert!(parse_build_inputs(&unsafe_archive).is_err());
        assert!(parse_build_inputs(&test_inputs()).is_ok());
    }

    #[test]
    fn build_input_refresh_warning_is_optional_and_preserved() {
        let mut writer = ZipWriter::new(std::io::Cursor::new(Vec::new()));
        writer
            .start_file("build-input.json", SimpleFileOptions::default())
            .unwrap();
        writer
            .write_all(
                br#"{"name":"Sample","package":"com.example.sample","url":"https://example.com","config_json":{},"site_defaults_warning":"Website defaults could not be refreshed before the build."}"#,
            )
            .unwrap();
        let parsed = parse_build_inputs(&writer.finish().unwrap().into_inner()).unwrap();
        assert_eq!(
            parsed.metadata.site_defaults_warning.as_deref(),
            Some("Website defaults could not be refreshed before the build.")
        );
        assert_eq!(
            parse_build_inputs(&test_inputs())
                .unwrap()
                .metadata
                .site_defaults_warning,
            None
        );
    }

    #[test]
    fn build_metadata_rejects_invalid_application_package() {
        let inputs = parse_build_inputs(&test_inputs()).unwrap();
        assert!(validate_metadata(&inputs.metadata).is_ok());
        let mut invalid = inputs.metadata;
        invalid.package = "com.example/escape".to_owned();
        assert!(validate_metadata(&invalid).is_err());
    }

    #[test]
    fn default_apk_filename_uses_a_safe_app_name() {
        assert_eq!(default_apk_filename("My App"), "My App.apk");
        assert_eq!(default_apk_filename("A/B: C."), "A-B- C.apk");
        assert_eq!(default_apk_filename("CON"), "_CON.apk");
        assert_eq!(default_apk_filename("..."), "App.apk");
    }

    #[tokio::test]
    async fn writes_firebase_config_when_project_app_directory_is_missing() {
        let project = temp_path("firebase-input");
        let input_dir = project.join(".build-inputs");
        fs::create_dir_all(&input_dir).await.unwrap();
        let inputs = BuildInputs {
            metadata: BuildMetadata {
                name: "Sample".to_owned(),
                package: "com.example.sample".to_owned(),
                url: "https://example.com".to_owned(),
                config_json: serde_json::json!({}),
                github_token: None,
                site_defaults_warning: None,
            },
            files: HashMap::from([(
                "google-services.json".to_owned(),
                b"{\"project_info\":{}}".to_vec(),
            )]),
        };

        write_input_files(&inputs, &input_dir, &project)
            .await
            .unwrap();
        assert_eq!(
            fs::read(project.join("app/google-services.json"))
                .await
                .unwrap(),
            b"{\"project_info\":{}}"
        );
        fs::remove_dir_all(project).await.unwrap();
    }

    #[tokio::test]
    async fn generated_signing_password_is_saved_for_future_builds() {
        let directory = temp_path("signing-password");
        fs::create_dir_all(&directory).await.unwrap();
        let keystore = directory.join("app.jks");
        let password_file = directory.join("app.password");

        let first = load_or_create_keystore_password(&keystore, &password_file)
            .await
            .unwrap();
        let second = load_or_create_keystore_password(&keystore, &password_file)
            .await
            .unwrap();

        assert_eq!(first, second);
        assert_ne!(first, LEGACY_KEYSTORE_PASSWORD);
        fs::remove_dir_all(directory).await.unwrap();
    }

    #[tokio::test]
    async fn wrapper_generation_receives_the_keystore_password() {
        let directory = temp_path("gradle-password-env");
        fs::create_dir_all(&directory).await.unwrap();
        let script = directory.join(if cfg!(windows) {
            "gradle.bat"
        } else {
            "gradle.sh"
        });
        let contents = if cfg!(windows) {
            "@echo off\r\nif \"%ALEX_KEYSTORE_PASSWORD%\"==\"test-password\" exit /b 0\r\nexit /b 1\r\n"
        } else {
            "#!/bin/sh\n[ \"$ALEX_KEYSTORE_PASSWORD\" = \"test-password\" ]\n"
        };
        fs::write(&script, contents).await.unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut permissions = fs::metadata(&script).await.unwrap().permissions();
            permissions.set_mode(0o755);
            fs::set_permissions(&script, permissions).await.unwrap();
        }
        let toolchain = toolchain::Toolchain {
            keytool: directory.join("keytool"),
            gradle: script.clone(),
            sdk_root: directory.join("sdk"),
            apksigner: directory.join("apksigner"),
            java_home: directory.join("jdk"),
        };

        run_command(
            &script,
            &[],
            None,
            &toolchain,
            Some(("ALEX_KEYSTORE_PASSWORD", "test-password")),
        )
        .await
        .unwrap();

        fs::remove_dir_all(directory).await.unwrap();
    }
}
