use super::*;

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
