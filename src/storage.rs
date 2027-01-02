use anyhow::Context;
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use sqlx::MySqlPool;
use std::{
    env,
    io::{Read, Write},
    path::PathBuf,
};
use tokio::fs;
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ImageStorage {
    Mysql,
    Filesystem,
}

impl ImageStorage {
    pub(crate) fn from_env() -> anyhow::Result<Self> {
        match env::var("ALEX_IMAGE_STORAGE")
            .unwrap_or_else(|_| "filesystem".to_owned())
            .to_ascii_lowercase()
            .as_str()
        {
            "mysql" => Ok(Self::Mysql),
            "filesystem" => Ok(Self::Filesystem),
            _ => anyhow::bail!("ALEX_IMAGE_STORAGE must be mysql or filesystem"),
        }
    }
}

fn image_path(app_id: &str, image_key: &str) -> anyhow::Result<PathBuf> {
    let app_id = Uuid::parse_str(app_id).context("invalid app ID for image storage")?;
    let relative_path = match image_key {
        "icon.png" => PathBuf::from("icon.png"),
        "customization/splash.png"
        | "customization/site-logo.png"
        | "customization/site-hero.png"
        | "customization/onboarding-background.png"
        | "customization/slide-0.png"
        | "customization/slide-1.png"
        | "customization/slide-2.png"
        | "customization/slide-3.png"
        | "customization/slide-4.png" => PathBuf::from(image_key),
        _ => anyhow::bail!("unknown image storage key"),
    };
    Ok(PathBuf::from("uploads")
        .join(app_id.to_string())
        .join(relative_path))
}

pub(crate) fn image_reference(
    storage: ImageStorage,
    app_id: &str,
    image_key: &str,
) -> anyhow::Result<String> {
    match storage {
        ImageStorage::Mysql => Ok(format!("mysql:{image_key}")),
        ImageStorage::Filesystem => Ok(image_path(app_id, image_key)?
            .to_string_lossy()
            .into_owned()),
    }
}

fn compress(data: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(data)?;
    Ok(encoder.finish()?)
}

fn decompress(data: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut decoder = GzDecoder::new(data);
    let mut decoded = Vec::new();
    decoder.read_to_end(&mut decoded)?;
    Ok(decoded)
}

pub(crate) async fn store_image(
    db: &MySqlPool,
    storage: ImageStorage,
    app_id: &str,
    image_key: &str,
    data: &[u8],
) -> anyhow::Result<()> {
    match storage {
        ImageStorage::Mysql => {
            let compressed_data = compress(data)?;
            sqlx::query(
                "INSERT INTO app_images (app_id,image_key,compressed_data) VALUES (?,?,?) \
                 ON DUPLICATE KEY UPDATE compressed_data=VALUES(compressed_data)",
            )
            .bind(app_id)
            .bind(image_key)
            .bind(compressed_data)
            .execute(db)
            .await?;
        }
        ImageStorage::Filesystem => {
            let path = image_path(app_id, image_key)?;
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).await?;
            }
            fs::write(path, data).await?;
        }
    }
    Ok(())
}

pub(crate) async fn load_image(
    db: &MySqlPool,
    storage: ImageStorage,
    app_id: &str,
    image_key: &str,
) -> anyhow::Result<Option<Vec<u8>>> {
    let load_from_mysql = || async {
        let compressed_data: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT compressed_data FROM app_images WHERE app_id=? AND image_key=?",
        )
        .bind(app_id)
        .bind(image_key)
        .fetch_optional(db)
        .await?;
        compressed_data.map(|data| decompress(&data)).transpose()
    };
    let load_from_filesystem = || async {
        let path = image_path(app_id, image_key)?;
        if fs::try_exists(&path).await? {
            Ok(Some(fs::read(path).await?))
        } else {
            Ok(None)
        }
    };

    match storage {
        ImageStorage::Mysql => match load_from_mysql().await? {
            Some(data) => Ok(Some(data)),
            None => load_from_filesystem().await,
        },
        ImageStorage::Filesystem => match load_from_filesystem().await? {
            Some(data) => Ok(Some(data)),
            None => load_from_mysql().await,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compressed_images_round_trip_and_reduce_repetitive_data() {
        let image_data = vec![42; 4096];
        let compressed = compress(&image_data).expect("image data should compress");

        assert!(compressed.len() < image_data.len());
        assert_eq!(decompress(&compressed).unwrap(), image_data);
    }

    #[test]
    fn image_paths_only_allow_supported_image_names() {
        let app_id = "c857192c-bb64-4063-97cb-2923e236aae1";

        assert_eq!(
            image_path(app_id, "customization/slide-4.png").unwrap(),
            PathBuf::from("uploads")
                .join(app_id)
                .join("customization")
                .join("slide-4.png")
        );
        assert!(image_path(app_id, "../secret").is_err());
        assert!(image_path("not-an-id", "icon.png").is_err());
    }
}
