use super::*;

pub(super) async fn generate_android_icons(
    source: Option<&str>,
    source_data: Option<&[u8]>,
    project: &FsPath,
) -> anyhow::Result<()> {
    let image = match source {
        Some(path) => image::open(path)?.resize_to_fill(1024, 1024, FilterType::Lanczos3),
        None => match source_data {
            Some(bytes) => {
                image::load_from_memory(bytes)?.resize_to_fill(1024, 1024, FilterType::Lanczos3)
            }
            None => image::DynamicImage::ImageRgba8(ImageBuffer::from_pixel(
                1024,
                1024,
                Rgba([91, 77, 255, 255]),
            )),
        },
    };
    let base = project.join("app/src/main/res");
    for (density, size) in [
        ("mdpi", 48),
        ("hdpi", 72),
        ("xhdpi", 96),
        ("xxhdpi", 144),
        ("xxxhdpi", 192),
    ] {
        let dir = base.join(format!("mipmap-{density}"));
        tokio::fs::create_dir_all(&dir).await?;
        let resized = image.resize_exact(size, size, FilterType::Lanczos3);
        resized.save(dir.join("ic_launcher.png"))?;
        resized.save(dir.join("ic_launcher_foreground.png"))?;
    }
    let play = project.join("app/src/main/play-icon.png");
    image.save(play)?;
    Ok(())
}

pub(super) async fn render_android_project(
    project: &FsPath,
    name: &str,
    package: &str,
    url: &str,
    config: Value,
) -> anyhow::Result<()> {
    let mut env = Environment::new();
    env.add_template(
        "settings.gradle.kts",
        include_str!("../templates/settings.gradle.kts.j2"),
    )?;
    env.add_template(
        "build.gradle.kts",
        include_str!("../templates/build.gradle.kts.j2"),
    )?;
    env.add_template(
        "manifest.xml",
        include_str!("../templates/AndroidManifest.xml.j2"),
    )?;
    env.add_template(
        "MainActivity.kt",
        include_str!("../templates/MainActivity.kt.j2"),
    )?;
    env.add_template(
        "SplashActivity.kt",
        include_str!("../templates/SplashActivity.kt.j2"),
    )?;
    env.add_template("splash.json", include_str!("../templates/splash.json.j2"))?;
    env.add_template(
        "OnboardingActivity.kt",
        include_str!("../templates/OnboardingActivity.kt.j2"),
    )?;
    env.add_template(
        "AlexMessagingService.kt",
        include_str!("../templates/AlexMessagingService.kt.j2"),
    )?;
    env.add_template(
        "gradle.properties",
        include_str!("../templates/gradle.properties.j2"),
    )?;
    env.add_template("strings.xml", include_str!("../templates/strings.xml.j2"))?;
    env.add_template("styles.xml", include_str!("../templates/styles.xml.j2"))?;
    env.add_template(
        "adaptive-icon.xml",
        include_str!("../templates/adaptive-icon.xml.j2"),
    )?;
    env.add_template("colors.xml", include_str!("../templates/colors.xml.j2"))?;
    let duration = config
        .get("splash")
        .and_then(|v| v.get("duration"))
        .and_then(Value::as_u64)
        .unwrap_or(1800)
        .clamp(500, 5000);
    let splash_settings = config.get("splash").unwrap_or(&Value::Null);
    let splash_has_image = splash_settings
        .get("image")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let splash_show_site_icon = splash_settings
        .get("show_site_icon")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let splash_show_text = splash_settings
        .get("show_text")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let configured_splash_type = config
        .pointer("/splash/type")
        .and_then(Value::as_str)
        .filter(|kind| matches!(*kind, "lottie" | "slideshow" | "static"))
        .unwrap_or("static");
    let splash_type = if splash_has_image || splash_show_site_icon {
        "slideshow"
    } else if configured_splash_type == "lottie" {
        "lottie"
    } else {
        "static"
    };
    let splash_image_fit =
        if splash_settings.get("image_source").and_then(Value::as_str) == Some("site-logo") {
            "contain"
        } else {
            "cover"
        };
    let site_title = config
        .pointer("/site_metadata/title")
        .and_then(Value::as_str)
        .filter(|title| !title.trim().is_empty())
        .unwrap_or(name);
    let mut slides: Vec<Value> = config
        .get("onboarding")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(5)
        .enumerate()
        .map(|(index, slide)| {
            let title = slide
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("Welcome");
            let description = slide
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("");
            let has_image = slide.get("image").and_then(Value::as_bool).unwrap_or(false);
            let layout = slide
                .get("layout")
                .and_then(Value::as_str)
                .filter(|layout| matches!(*layout, "image" | "mixed" | "text"))
                .unwrap_or("text");
            let image_fit = slide
                .get("image_fit")
                .and_then(Value::as_str)
                .filter(|fit| matches!(*fit, "cover" | "contain" | "fill"))
                .unwrap_or("cover");
            let image_position = slide
                .get("image_position")
                .and_then(Value::as_str)
                .filter(|position| matches!(*position, "top" | "center" | "bottom"))
                .unwrap_or("center");
            let text_alignment = slide
                .get("text_alignment")
                .and_then(Value::as_str)
                .filter(|alignment| matches!(*alignment, "left" | "center" | "right"))
                .unwrap_or("center");
            let card_color = slide
                .get("card_color")
                .and_then(Value::as_str)
                .filter(|color| {
                    color.len() == 7
                        && color.starts_with('#')
                        && color[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
                })
                .unwrap_or("#FFFFFF");
            let card_radius = slide
                .get("card_radius")
                .and_then(Value::as_u64)
                .unwrap_or(28)
                .clamp(0, 40);
            let card_shadow = slide
                .get("card_shadow")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            json!({
                "title": serde_json::to_string(title).unwrap_or_else(|_| "\"Welcome\"".into()),
                "description": serde_json::to_string(description).unwrap_or_else(|_| "\"\"".into()),
                "image": has_image,
                "layout": layout,
                "image_fit": image_fit,
                "image_position": image_position,
                "text_alignment": text_alignment,
                "card_color": card_color,
                "card_radius": card_radius,
                "card_shadow": if card_shadow { "true" } else { "false" },
                "image_asset": if has_image { format!("slide-{index}.png") } else { String::new() }
            })
        })
        .collect();
    if slides.is_empty() {
        let site_title = config
            .pointer("/site_metadata/title")
            .and_then(Value::as_str)
            .filter(|title| !title.trim().is_empty())
            .unwrap_or(name);
        let site_description = config
            .pointer("/site_metadata/description")
            .and_then(Value::as_str)
            .filter(|description| !description.trim().is_empty())
            .unwrap_or("A better way to experience our website.");
        slides.push(json!({
            "title": serde_json::to_string(site_title)?,
            "description": serde_json::to_string(site_description)?,
            "image_asset": "",
            "layout": "text",
            "image_fit": "cover",
            "image_position": "center",
            "text_alignment": "center",
            "card_color": "#FFFFFF",
            "card_radius": 28,
            "card_shadow": "true"
        }));
    }
    let onboarding_settings = config.get("onboarding_settings").unwrap_or(&Value::Null);
    let default_button_y = if onboarding_settings
        .get("button_placement")
        .and_then(Value::as_str)
        == Some("top")
    {
        14
    } else {
        88
    };
    let button_x = onboarding_settings
        .get("button_x")
        .and_then(Value::as_i64)
        .unwrap_or(50)
        .clamp(0, 100);
    let button_y = onboarding_settings
        .get("button_y")
        .and_then(Value::as_i64)
        .unwrap_or(default_button_y)
        .clamp(0, 100);
    let button_width = onboarding_settings
        .get("button_width")
        .and_then(Value::as_i64)
        .unwrap_or(66)
        .clamp(25, 100);
    let button_text_size = onboarding_settings
        .get("button_text_size")
        .and_then(Value::as_i64)
        .unwrap_or(14)
        .clamp(10, 24);
    fn onboarding_setting<'a>(
        settings: &'a Value,
        name: &str,
        allowed: &[&str],
        default: &'a str,
    ) -> &'a str {
        settings
            .get(name)
            .and_then(Value::as_str)
            .filter(|value| allowed.contains(value))
            .unwrap_or(default)
    }
    fn onboarding_color<'a>(settings: &'a Value, name: &str, default: &'a str) -> &'a str {
        settings
            .get(name)
            .and_then(Value::as_str)
            .filter(|color| {
                color.len() == 7
                    && color.starts_with('#')
                    && color[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
            })
            .unwrap_or(default)
    }
    let primary_color = onboarding_color(onboarding_settings, "primary_color", "#5B4DFF");
    let secondary_color = onboarding_color(onboarding_settings, "secondary_color", "#475569");
    let button_color_source = onboarding_setting(
        onboarding_settings,
        "button_color_source",
        &["primary", "secondary", "custom"],
        "primary",
    );
    let button_color = match button_color_source {
        "secondary" => secondary_color,
        "custom" => onboarding_color(onboarding_settings, "button_color", primary_color),
        _ => primary_color,
    };
    let button_text_color = onboarding_color(onboarding_settings, "button_text_color", "#FFFFFF");
    let button_radius = onboarding_settings
        .get("button_radius")
        .and_then(Value::as_i64)
        .unwrap_or(10)
        .clamp(0, 28);
    let use_cards = if onboarding_settings
        .get("use_cards")
        .and_then(Value::as_bool)
        .unwrap_or(true)
    {
        "true"
    } else {
        "false"
    };
    let button_label = onboarding_settings
        .get("button_label")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty() && value.len() <= 32)
        .unwrap_or("Continue");
    let finish_label = onboarding_settings
        .get("finish_label")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty() && value.len() <= 32)
        .unwrap_or("Get started");
    let background = onboarding_settings
        .get("background")
        .and_then(Value::as_str)
        .filter(|value| {
            value.len() == 7
                && value.starts_with('#')
                && value[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
        })
        .unwrap_or("#FAF9FF");
    let slide_title = slides
        .first()
        .and_then(|slide| slide["title"].as_str())
        .unwrap_or("\"Welcome\"");
    let xml_name = name
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;");
    let cleartext = reqwest::Url::parse(url)?.scheme() == "http";
    let cleartext_traffic = if cleartext { "true" } else { "false" };
    let context = json!({
        "app_name": name,
        "app_name_kotlin": serde_json::to_string(name)?,
        "app_name_xml": xml_name,
        "package": package,
        "url_kotlin": serde_json::to_string(url)?,
        "cleartext": cleartext_traffic,
        "duration": duration,
        "splash_type": splash_type,
        "splash_has_image": if splash_has_image { "true" } else { "false" },
        "splash_show_site_icon": if splash_show_site_icon { "true" } else { "false" },
        "splash_show_text": if splash_show_text { "true" } else { "false" },
        "splash_image_fit": splash_image_fit,
        "site_title_kotlin": serde_json::to_string(site_title)?,
        "slide_title_kotlin": slide_title,
        "slides": slides,
        "onboarding_settings": {
            "button_x": button_x,
            "button_y": button_y,
            "button_width": button_width,
            "button_text_size": button_text_size,
            "button_radius": button_radius,
            "button_style": onboarding_setting(onboarding_settings, "button_style", &["filled", "outline", "text"], "filled"),
            "button_color": button_color,
            "button_text_color": button_text_color,
            "button_label": serde_json::to_string(button_label)?,
            "finish_label": serde_json::to_string(finish_label)?,
            "show_skip": if onboarding_settings.get("show_skip").and_then(Value::as_bool).unwrap_or(true) { "true" } else { "false" },
            "background": background,
            "primary_color": primary_color,
            "secondary_color": secondary_color,
            "use_cards": use_cards
        }
    });
    let package_dir = format!("app/src/main/java/{}", package.replace('.', "/"));
    let strings_path = "app/src/main/res/values/strings.xml".to_owned();
    let styles_path = "app/src/main/res/values/styles.xml".to_owned();
    let colors_path = "app/src/main/res/values/colors.xml".to_owned();
    let adaptive_icon_path = "app/src/main/res/mipmap-anydpi-v26/ic_launcher.xml".to_owned();
    let splash_animation_path = "app/src/main/assets/splash.json".to_owned();
    let splash_path = format!("{package_dir}/SplashActivity.kt");
    let onboarding_path = format!("{package_dir}/OnboardingActivity.kt");
    let messaging_path = format!("{package_dir}/AlexMessagingService.kt");
    for (template, output) in [
        ("settings.gradle.kts", "settings.gradle.kts"),
        ("build.gradle.kts", "app/build.gradle.kts"),
        ("manifest.xml", "app/src/main/AndroidManifest.xml"),
        ("MainActivity.kt", &format!("{package_dir}/MainActivity.kt")),
        ("SplashActivity.kt", &splash_path),
        ("OnboardingActivity.kt", &onboarding_path),
        ("AlexMessagingService.kt", &messaging_path),
        ("gradle.properties", "gradle.properties"),
        ("strings.xml", &strings_path),
        ("styles.xml", &styles_path),
        ("colors.xml", &colors_path),
        ("adaptive-icon.xml", &adaptive_icon_path),
        ("splash.json", &splash_animation_path),
    ] {
        let rendered = env.get_template(template)?.render(&context)?;
        let path = project.join(output);
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        tokio::fs::write(path, rendered).await?;
    }
    Ok(())
}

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
        "site-logo" => "site-logo.png",
        "site-hero" => "site-hero.png",
        "upload" => "splash.png",
        _ => anyhow::bail!("unknown splash image source"),
    };
    if splash_enabled {
        copy_stored_image(
            db,
            storage,
            app_id,
            &format!("customization/{splash_source}"),
            &asset_dir.join("splash.png"),
            true,
            "Choose a website image or upload a splash image before building",
        )
        .await?;
    } else if tokio::fs::try_exists(asset_dir.join("splash.png")).await? {
        tokio::fs::remove_file(asset_dir.join("splash.png")).await?;
    }
    for (filename, required) in [
        (
            "site-logo.png",
            splash
                .get("show_site_icon")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        ),
        ("site-hero.png", false),
    ] {
        copy_stored_image(
            db,
            storage,
            app_id,
            &format!("customization/{filename}"),
            &asset_dir.join(filename),
            required,
            "website icon is unavailable; fetch website defaults or upload an icon",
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
        if slide.get("image").and_then(Value::as_bool).unwrap_or(false) {
            copy_stored_image(
                db,
                storage,
                app_id,
                &format!("customization/{filename}"),
                &destination,
                true,
                &format!("Upload an image for onboarding slide {}", index + 1),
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
) -> anyhow::Result<()> {
    if let Some(bytes) = load_image(db, storage, app_id, image_key).await? {
        tokio::fs::write(destination, bytes).await?;
    } else if required {
        anyhow::bail!("{missing_message}");
    } else if tokio::fs::try_exists(&destination).await? {
        tokio::fs::remove_file(destination).await?;
    }
    Ok(())
}
