use super::*;

pub(super) use crate::project_generation::{generate_android_icons, render_android_project};

pub(super) async fn copy_customization_media(
    db: &MySqlPool,
    storage: ImageStorage,
    app_id: &str,
    config: &Value,
    project: &FsPath,
) -> anyhow::Result<()> {
    let asset_dir = project.join("app/src/main/assets");
    tokio::fs::create_dir_all(&asset_dir).await?;
    let splash = config.get("splash").unwrap_or(&Value::Null);
    let splash_enabled = splash
        .get("image")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let splash_source = match splash
        .get("image_source")
        .and_then(Value::as_str)
        .unwrap_or("upload")
    {
        "site-logo" => ("site-logo.png", "/splash/image_source"),
        "site-hero" => ("site-hero.png", "/splash/image_source"),
        "upload" => ("splash.png", "/splash/image"),
        _ => {
            return Err(crate::offline_utils::SettingsValidationError::new(
                "/splash/image_source",
                "choose upload, site-logo, or site-hero as the splash image source",
            )
            .into());
        }
    };
    if splash_enabled {
        copy_stored_image(
            db,
            storage,
            app_id,
            &format!("customization/{}", splash_source.0),
            &asset_dir.join("splash.png"),
            true,
            "Choose a website image or upload a splash image before building",
            splash_source.1,
        )
        .await?;
    } else if tokio::fs::try_exists(asset_dir.join("splash.png")).await? {
        tokio::fs::remove_file(asset_dir.join("splash.png")).await?;
    }
    for (filename, required, settings_path) in [
        (
            "site-logo.png",
            splash
                .get("show_site_icon")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            "/splash/show_site_icon",
        ),
        ("site-hero.png", false, "/splash/image_source"),
    ] {
        copy_stored_image(
            db,
            storage,
            app_id,
            &format!("customization/{filename}"),
            &asset_dir.join(filename),
            required,
            "website icon is unavailable; fetch website defaults or upload an icon",
            settings_path,
        )
        .await?;
    }
    for (index, slide) in config
        .get("onboarding")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(5)
        .enumerate()
    {
        let filename = format!("slide-{index}.png");
        let destination = asset_dir.join(&filename);
        let settings_path = format!("/onboarding/{index}/image");
        if slide.get("image").and_then(Value::as_bool).unwrap_or(false) {
            copy_stored_image(
                db,
                storage,
                app_id,
                &format!("customization/{filename}"),
                &destination,
                true,
                &format!("Upload an image for onboarding slide {}", index + 1),
                &settings_path,
            )
            .await?;
        } else if tokio::fs::try_exists(&destination).await? {
            tokio::fs::remove_file(destination).await?;
        }
    }
    Ok(())
}

pub(super) async fn copy_stored_image(
    db: &MySqlPool,
    storage: ImageStorage,
    app_id: &str,
    image_key: &str,
    destination: &FsPath,
    required: bool,
    missing_message: &str,
    settings_path: &str,
) -> anyhow::Result<()> {
    if let Some(bytes) = load_image(db, storage, app_id, image_key).await? {
        tokio::fs::write(destination, bytes).await?;
    } else if required {
        return Err(crate::offline_utils::SettingsValidationError::new(
            settings_path,
            missing_message,
        )
        .into());
    } else if tokio::fs::try_exists(&destination).await? {
        tokio::fs::remove_file(destination).await?;
    }
    Ok(())
}
