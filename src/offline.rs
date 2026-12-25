use super::*;

const MAX_OFFLINE_UNPACKED_BYTES: u64 = 100 * 1024 * 1024;

pub(super) async fn upload_offline_site(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    mut multipart: Multipart,
) -> ApiResult<Json<Value>> {
    own_app(&state.db, &headers, &id).await?;
    while let Some(field) = multipart.next_field().await? {
        if field.name() != Some("site") {
            continue;
        }
        let bytes = field.bytes().await?;
        if bytes.is_empty() || bytes.len() > 50 * 1024 * 1024 {
            return Err(anyhow!("offline site ZIP must be between 1 byte and 50 MB").into());
        }
        validate_offline_archive(&bytes)?;
        let directory = PathBuf::from("uploads").join(&id);
        tokio::fs::create_dir_all(&directory).await?;
        tokio::fs::write(directory.join("offline-site.zip"), &bytes).await?;
        let mut config: Value = sqlx::query_scalar("SELECT config_json FROM apps WHERE id=?")
            .bind(&id)
            .fetch_one(&state.db)
            .await?;
        if !config.is_object() {
            config = json!({});
        }
        if !config["offline"].is_object() {
            config["offline"] = json!({});
        }
        config["offline"]["source"] = json!("upload");
        sqlx::query("UPDATE apps SET config_json=? WHERE id=?")
            .bind(config)
            .bind(id)
            .execute(&state.db)
            .await?;
        return Ok(Json(json!({"ok":true})));
    }
    Err(anyhow!("multipart form must include a site ZIP file").into())
}

pub(super) fn validate_offline_archive(bytes: &[u8]) -> anyhow::Result<()> {
    let mut archive =
        ZipArchive::new(Cursor::new(bytes)).context("offline site must be a ZIP file")?;
    if archive.len() > 2000 {
        anyhow::bail!("offline site ZIP contains too many files (maximum 2,000)");
    }
    let mut total_size = 0u64;
    for index in 0..archive.len() {
        let entry = archive.by_index(index)?;
        if entry.enclosed_name().is_none() {
            anyhow::bail!("offline site ZIP contains an unsafe file path");
        }
        if entry
            .unix_mode()
            .map(|mode| mode & 0o170000 == 0o120000)
            .unwrap_or(false)
        {
            anyhow::bail!("offline site ZIP must not contain symbolic links");
        }
        total_size = total_size.saturating_add(entry.size());
        if total_size > 100 * 1024 * 1024 {
            anyhow::bail!("offline site ZIP expands beyond the 100 MB limit");
        }
    }
    Ok(())
}

pub(super) fn github_repository_parts(repository: &str) -> anyhow::Result<(String, String)> {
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

pub(super) fn validate_offline_config(config: &Value) -> anyhow::Result<()> {
    let offline = config.get("offline").unwrap_or(&Value::Null);
    let source = offline
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or("fallback");
    if !matches!(source, "fallback" | "github" | "upload") {
        anyhow::bail!("offline source must be fallback, github, or upload");
    }
    if source == "github" {
        let repository = offline
            .get("repository")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("enter a GitHub repository URL"))?;
        github_repository_parts(repository)?;
        let branch = offline
            .get("branch")
            .and_then(Value::as_str)
            .unwrap_or("main");
        if branch.trim().is_empty() || branch.len() > 200 || branch.chars().any(char::is_control) {
            anyhow::bail!("GitHub branch must be 1–200 characters");
        }
    }
    if let Some(directory) = offline.get("directory").and_then(Value::as_str) {
        if !directory.trim().is_empty() {
            safe_relative_path(directory)?;
        }
    }
    for (field, limit) in [("title", 100), ("message", 500)] {
        if offline
            .get(field)
            .and_then(Value::as_str)
            .is_some_and(|text| text.len() > limit || text.chars().any(char::is_control))
        {
            anyhow::bail!("offline {field} must be at most {limit} characters");
        }
    }
    Ok(())
}

pub(super) fn safe_relative_path(value: &str) -> anyhow::Result<PathBuf> {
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

pub(super) fn github_encryption_key() -> anyhow::Result<[u8; 32]> {
    let encoded = env::var("ALEX_GITHUB_ENCRYPTION_KEY").context(
        "set ALEX_GITHUB_ENCRYPTION_KEY to a persistent 64-character hex key before saving a GitHub token",
    )?;
    if encoded.len() != 64 {
        anyhow::bail!("ALEX_GITHUB_ENCRYPTION_KEY must be exactly 64 hexadecimal characters");
    }
    let mut key = [0u8; 32];
    for (index, pair) in encoded.as_bytes().chunks_exact(2).enumerate() {
        let hex = std::str::from_utf8(pair)?;
        key[index] = u8::from_str_radix(hex, 16)
            .context("ALEX_GITHUB_ENCRYPTION_KEY must contain only hexadecimal characters")?;
    }
    Ok(key)
}

pub(super) fn encrypt_github_token(token: &str) -> anyhow::Result<String> {
    let key = github_encryption_key()?;
    let nonce_bytes: [u8; 12] = Uuid::new_v4().as_bytes()[..12]
        .try_into()
        .expect("UUID nonce has twelve bytes");
    encrypt_token_with_key(&key, nonce_bytes, token)
}

pub(super) fn encrypt_token_with_key(
    key_bytes: &[u8; 32],
    nonce_bytes: [u8; 12],
    token: &str,
) -> anyhow::Result<String> {
    let unbound = UnboundKey::new(&AES_256_GCM, key_bytes)
        .map_err(|_| anyhow!("could not initialize GitHub token encryption"))?;
    let key = LessSafeKey::new(unbound);
    let mut encrypted = token.as_bytes().to_vec();
    key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key(nonce_bytes),
        Aad::empty(),
        &mut encrypted,
    )
    .map_err(|_| anyhow!("could not encrypt GitHub token"))?;
    Ok(format!(
        "{}:{}",
        hex_encode(&nonce_bytes),
        hex_encode(&encrypted)
    ))
}

pub(super) fn decrypt_github_token(ciphertext: &str) -> anyhow::Result<String> {
    decrypt_token_with_key(&github_encryption_key()?, ciphertext)
}

pub(super) fn decrypt_token_with_key(
    key_bytes: &[u8; 32],
    ciphertext: &str,
) -> anyhow::Result<String> {
    let (nonce_hex, encrypted_hex) = ciphertext
        .split_once(':')
        .ok_or_else(|| anyhow!("stored GitHub token has an invalid format"))?;
    let nonce: [u8; 12] = hex_decode(nonce_hex)?
        .try_into()
        .map_err(|_| anyhow!("stored GitHub token has an invalid nonce"))?;
    let mut encrypted = hex_decode(encrypted_hex)?;
    let unbound = UnboundKey::new(&AES_256_GCM, key_bytes)
        .map_err(|_| anyhow!("could not initialize GitHub token encryption"))?;
    let key = LessSafeKey::new(unbound);
    let token = key
        .open_in_place(
            Nonce::assume_unique_for_key(nonce),
            Aad::empty(),
            &mut encrypted,
        )
        .map_err(|_| anyhow!("could not decrypt GitHub token; check ALEX_GITHUB_ENCRYPTION_KEY"))?;
    Ok(std::str::from_utf8(token)?.to_owned())
}

pub(super) fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(DIGITS[(byte >> 4) as usize] as char);
        encoded.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    encoded
}

pub(super) fn hex_decode(encoded: &str) -> anyhow::Result<Vec<u8>> {
    if encoded.len() % 2 != 0 {
        anyhow::bail!("encrypted token contains invalid hexadecimal data");
    }
    encoded
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let pair = std::str::from_utf8(pair)?;
            u8::from_str_radix(pair, 16)
                .context("encrypted token contains invalid hexadecimal data")
        })
        .collect()
}

pub(super) async fn fetch_github_archive(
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

pub(super) fn extract_offline_archive(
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

pub(super) async fn prepare_offline_site(
    state: &AppState,
    app_id: &str,
    build_id: &str,
    config: &Value,
    encrypted_github_token: Option<&str>,
    project: &FsPath,
) -> anyhow::Result<()> {
    let offline = config.get("offline").unwrap_or(&Value::Null);
    let source = offline
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or("fallback");
    let directory = offline
        .get("directory")
        .and_then(Value::as_str)
        .unwrap_or("");
    let destination = project.join("app/src/main/assets/offline-site");
    if tokio::fs::try_exists(&destination).await? {
        tokio::fs::remove_dir_all(&destination).await?;
    }
    match source {
        "github" => {
            let repository = offline
                .get("repository")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("GitHub repository URL is missing"))?;
            let branch = offline
                .get("branch")
                .and_then(Value::as_str)
                .filter(|branch| !branch.trim().is_empty())
                .unwrap_or("main");
            emit(state, build_id, "Fetching offline site from GitHub...");
            let token = encrypted_github_token
                .map(decrypt_github_token)
                .transpose()?;
            let archive = fetch_github_archive(repository, branch, token.as_deref()).await?;
            let destination = destination.clone();
            let directory = directory.to_owned();
            tokio::task::spawn_blocking(move || {
                extract_offline_archive(&archive, &destination, &directory, true)
            })
            .await
            .context("offline site extraction task failed")??;
        }
        "upload" => {
            emit(state, build_id, "Preparing uploaded offline site...");
            let archive_path = PathBuf::from("uploads")
                .join(app_id)
                .join("offline-site.zip");
            let archive = tokio::fs::read(&archive_path)
                .await
                .context("upload a static-site ZIP in the Offline tab before building")?;
            let destination = destination.clone();
            let directory = directory.to_owned();
            tokio::task::spawn_blocking(move || {
                extract_offline_archive(&archive, &destination, &directory, false)
            })
            .await
            .context("offline site extraction task failed")??;
        }
        "fallback" => {
            tokio::fs::create_dir_all(&destination).await?;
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
        }
        other => anyhow::bail!("unsupported offline site source: {other}"),
    }
    Ok(())
}

pub(super) fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
