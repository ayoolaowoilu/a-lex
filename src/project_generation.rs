#[cfg(feature = "local-build")]
use image::{ImageBuffer, Rgba, imageops::FilterType};
use minijinja::Environment;
use serde_json::{Value, json};
use std::path::Path as FsPath;

fn kotlin_string(value: &str) -> String {
    serde_json::to_string(value)
        .unwrap_or_else(|_| "\"\"".into())
        .replace('$', "\\$")
}

fn integration_request(settings: Option<&Value>, label: &str) -> anyhow::Result<Value> {
    let settings = settings.unwrap_or(&Value::Null);
    let enabled = settings
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let endpoint = settings
        .get("endpoint")
        .and_then(Value::as_str)
        .unwrap_or("");
    let method = settings
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("POST")
        .to_ascii_uppercase();
    let body = settings.get("body").and_then(Value::as_str).unwrap_or("");
    if !enabled {
        return Ok(json!({
            "enabled": "false",
            "url": kotlin_string(""),
            "method": kotlin_string("POST"),
            "headers": kotlin_string("{}"),
            "body": kotlin_string(""),
            "trigger": kotlin_string("both")
        }));
    }
    let headers_value = settings.get("headers").unwrap_or(&Value::Null);
    if !headers_value.is_object() {
        anyhow::bail!("{label} headers must be a JSON object");
    }
    let headers = headers_value.as_object().cloned().unwrap_or_default();
    let url = reqwest::Url::parse(endpoint)
        .map_err(|error| anyhow::anyhow!("{label} endpoint is invalid: {error}"))?;
    if endpoint.len() > 2048
        || url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        anyhow::bail!("{label} endpoint must be a credential-free HTTPS URL under 2 KB");
    }
    if !matches!(method.as_str(), "GET" | "POST" | "PUT" | "DELETE") {
        anyhow::bail!("{label} method is not supported");
    }
    if body.len() > 4096 {
        anyhow::bail!("{label} request body exceeds the 4 KB limit");
    }
    if !body.is_empty() {
        serde_json::from_str::<Value>(body)
            .map_err(|error| anyhow::anyhow!("{label} body must be valid JSON: {error}"))?;
    }
    if method == "GET" && !body.is_empty() {
        anyhow::bail!("{label} GET requests cannot include a body");
    }
    for (name, value) in &headers {
        let valid_name = !name.is_empty()
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte));
        let valid_value = value
            .as_str()
            .is_some_and(|value| !value.contains('\r') && !value.contains('\n'));
        if !valid_name
            || matches!(
                name.to_ascii_lowercase().as_str(),
                "host"
                    | "content-length"
                    | "connection"
                    | "transfer-encoding"
                    | "x-alex-onboarding-event"
            )
            || !valid_value
        {
            anyhow::bail!("{label} contains an invalid HTTP header");
        }
    }
    let headers_json = serde_json::to_string(&headers)?;
    if headers_json.len() > 2048 {
        anyhow::bail!("{label} headers exceed the 2 KB limit");
    }
    let configured_trigger = settings
        .get("trigger")
        .and_then(Value::as_str)
        .unwrap_or("both");
    if enabled && !matches!(configured_trigger, "finish" | "skip" | "both") {
        anyhow::bail!("{label} trigger must be finish, skip, or both");
    }
    let trigger = if matches!(configured_trigger, "finish" | "skip" | "both") {
        configured_trigger
    } else {
        "both"
    };
    Ok(json!({
        "enabled": if enabled { "true" } else { "false" },
        "url": kotlin_string(endpoint),
        "method": kotlin_string(&method),
        "headers": kotlin_string(&headers_json),
        "body": kotlin_string(body),
        "trigger": kotlin_string(trigger)
    }))
}

#[cfg(feature = "local-build")]
pub(crate) async fn generate_android_icons(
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

pub(crate) async fn render_android_project(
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
        "BackgroundApiWorker.kt",
        include_str!("../templates/BackgroundApiWorker.kt.j2"),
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
                .filter(|layout| matches!(*layout, "image" | "mixed" | "overlay" | "text"))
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
            let image_position_x = slide
                .get("image_position_x")
                .and_then(Value::as_i64)
                .unwrap_or(50)
                .clamp(0, 100);
            let image_position_y = slide
                .get("image_position_y")
                .and_then(Value::as_i64)
                .unwrap_or(match image_position {
                    "top" => 0,
                    "bottom" => 100,
                    _ => 50,
                })
                .clamp(0, 100);
            let text_alignment = slide
                .get("text_alignment")
                .and_then(Value::as_str)
                .filter(|alignment| matches!(*alignment, "left" | "center" | "right"))
                .unwrap_or("center");
            let color_value = |name: &str, fallback: &'static str| {
                slide
                    .get(name)
                    .and_then(Value::as_str)
                    .filter(|color| {
                        color.len() == 7
                            && color.starts_with('#')
                            && color[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
                    })
                    .unwrap_or(fallback)
            };
            let number_value = |name: &str, fallback: i64, min: i64, max: i64| {
                slide
                    .get(name)
                    .and_then(Value::as_i64)
                    .unwrap_or(fallback)
                    .clamp(min, max)
            };
            let title_size = number_value("title_size", 25, 10, 48);
            let title_x = number_value("title_x", 50, 4, 96);
            let title_y = number_value("title_y", if layout == "text" { 38 } else { 60 }, 4, 96);
            let title_alignment = slide
                .get("title_alignment")
                .and_then(Value::as_str)
                .filter(|alignment| matches!(*alignment, "left" | "center" | "right"))
                .unwrap_or(text_alignment);
            let description_size = number_value("description_size", 15, 10, 48);
            let description_x = number_value("description_x", 50, 4, 96);
            let description_y = number_value(
                "description_y",
                if layout == "text" { 65 } else { 83 },
                4,
                96,
            );
            let description_alignment = slide
                .get("description_alignment")
                .and_then(Value::as_str)
                .filter(|alignment| matches!(*alignment, "left" | "center" | "right"))
                .unwrap_or(text_alignment);
            let card_color = color_value("card_color", "#FFFFFF");
            let text_elements = slide
                .get("text_elements")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .take(8)
                .filter_map(|element| {
                    let text = element
                        .get("text")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|text| !text.is_empty())?;
                    let text: String = text.chars().take(240).collect();
                    let alignment = element
                        .get("alignment")
                        .and_then(Value::as_str)
                        .filter(|alignment| matches!(*alignment, "left" | "center" | "right"))
                        .unwrap_or("center");
                    let color = element
                        .get("color")
                        .and_then(Value::as_str)
                        .filter(|color| {
                            color.len() == 7
                                && color.starts_with('#')
                                && color[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
                        })
                        .unwrap_or("#5B4DFF");
                    Some(json!({
                        "text": kotlin_string(&text),
                        "x": element.get("x").and_then(Value::as_i64).unwrap_or(50).clamp(4, 96),
                        "y": element.get("y").and_then(Value::as_i64).unwrap_or(50).clamp(4, 96),
                        "size": element.get("size").and_then(Value::as_i64).unwrap_or(20).clamp(10, 48),
                        "color": color,
                        "alignment": alignment,
                        "bold": if element.get("bold").and_then(Value::as_bool).unwrap_or(false) { "true" } else { "false" }
                    }))
                })
                .collect::<Vec<_>>();
            let card_radius = slide
                .get("card_radius")
                .and_then(Value::as_u64)
                .unwrap_or(24)
                .clamp(0, 40);
            let card_width = number_value("card_width", 88, 40, 100);
            let card_height = number_value("card_height", 78, 40, 100);
            let card_shadow = slide
                .get("card_shadow")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            json!({
                "title": kotlin_string(title),
                "description": kotlin_string(description),
                "image": has_image,
                "layout": layout,
                "show_skip": if slide.get("show_skip").and_then(Value::as_bool).unwrap_or(true) { "true" } else { "false" },
                "button_label": kotlin_string(slide.get("button_label").and_then(Value::as_str).filter(|value| value.len() <= 32).unwrap_or("")),
                "image_fit": image_fit,
                "image_position_x": image_position_x,
                "image_position_y": image_position_y,
                "text_alignment": text_alignment,
                "card_color": card_color,
                "card_radius": card_radius,
                "card_shadow": if card_shadow { "true" } else { "false" },
                "card_width": card_width,
                "card_height": card_height,
                "title_size": title_size,
                "title_color": color_value("title_color", "#232237"),
                "title_x": title_x,
                "title_y": title_y,
                "title_alignment": title_alignment,
                "title_bold": if slide.get("title_bold").and_then(Value::as_bool).unwrap_or(true) { "true" } else { "false" },
                "description_size": description_size,
                "description_color": color_value("description_color", "#77778B"),
                "description_x": description_x,
                "description_y": description_y,
                "description_alignment": description_alignment,
                "description_bold": if slide.get("description_bold").and_then(Value::as_bool).unwrap_or(false) { "true" } else { "false" },
                "text_elements": text_elements,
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
            "title": kotlin_string(site_title),
            "description": kotlin_string(site_description),
            "image_asset": "",
            "layout": "text",
            "show_skip": "true",
            "button_label": kotlin_string(""),
            "image_fit": "cover",
            "image_position": "center",
            "text_alignment": "center",
            "card_color": "#FFFFFF",
            "card_radius": 24,
            "card_shadow": "true",
            "card_width": 88,
            "card_height": 78,
            "title_size": 25,
            "title_color": "#232237",
            "title_x": 50,
            "title_y": 38,
            "title_alignment": "center",
            "title_bold": "true",
            "description_size": 15,
            "description_color": "#77778B",
            "description_x": 50,
            "description_y": 65,
            "description_alignment": "center",
            "description_bold": "false",
            "text_elements": []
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
    let integrations = config.get("integrations").unwrap_or(&Value::Null);
    let onboarding_close =
        integration_request(integrations.get("onboarding_close"), "Onboarding close API")?;
    let background_settings = integrations.get("background").unwrap_or(&Value::Null);
    let mut background_api = integration_request(Some(background_settings), "Background API")?;
    let background_interval = background_settings
        .get("interval_minutes")
        .and_then(Value::as_u64)
        .unwrap_or(60);
    if background_settings
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        && !(15..=1440).contains(&background_interval)
    {
        anyhow::bail!("Background API interval must be between 15 minutes and 24 hours");
    }
    background_api["interval_minutes"] = json!(background_interval.clamp(15, 1440));
    background_api["wifi_only"] = json!(if background_settings
        .get("wifi_only")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        "true"
    } else {
        "false"
    });
    background_api["charging"] = json!(if background_settings
        .get("charging")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        "true"
    } else {
        "false"
    });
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
        "app_name_kotlin": kotlin_string(name),
        "app_name_xml": xml_name,
        "package": package,
        "url_kotlin": kotlin_string(url),
        "cleartext": cleartext_traffic,
        "duration": duration,
        "splash_type": splash_type,
        "splash_has_image": if splash_has_image { "true" } else { "false" },
        "splash_show_site_icon": if splash_show_site_icon { "true" } else { "false" },
        "splash_show_text": if splash_show_text { "true" } else { "false" },
        "splash_image_fit": splash_image_fit,
        "site_title_kotlin": kotlin_string(site_title),
        "slide_title_kotlin": slide_title,
        "slides": slides,
        "integrations": {
            "onboarding_close": onboarding_close,
            "background": background_api
        },
        "onboarding_settings": {
            "background_image": if onboarding_settings.get("background_image").and_then(Value::as_bool).unwrap_or(false) { "true" } else { "false" },
            "button_x": button_x,
            "button_y": button_y,
            "button_width": button_width,
            "button_text_size": button_text_size,
            "button_radius": button_radius,
            "button_style": onboarding_setting(onboarding_settings, "button_style", &["filled", "outline", "text"], "filled"),
            "button_color": button_color,
            "button_text_color": button_text_color,
            "button_label": kotlin_string(button_label),
            "finish_label": kotlin_string(finish_label),
            "show_skip": if onboarding_settings.get("show_skip").and_then(Value::as_bool).unwrap_or(true) { "true" } else { "false" },
            "show_once": if onboarding_settings.get("show_once").and_then(Value::as_bool).unwrap_or(true) { "true" } else { "false" },
            "background": background,
            "primary_color": primary_color,
            "secondary_color": secondary_color,
            "use_cards": use_cards,
            "slide_transition": onboarding_setting(onboarding_settings, "slide_transition", &["fade", "slide", "zoom", "flip", "cards", "rotate", "rise"], "cards")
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
    let worker_path = format!("{package_dir}/BackgroundApiWorker.kt");
    let messaging_path = format!("{package_dir}/AlexMessagingService.kt");
    for (template, output) in [
        ("settings.gradle.kts", "settings.gradle.kts"),
        ("build.gradle.kts", "app/build.gradle.kts"),
        ("manifest.xml", "app/src/main/AndroidManifest.xml"),
        ("MainActivity.kt", &format!("{package_dir}/MainActivity.kt")),
        ("SplashActivity.kt", &splash_path),
        ("OnboardingActivity.kt", &onboarding_path),
        ("BackgroundApiWorker.kt", &worker_path),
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

#[cfg(feature = "local-build")]
pub(crate) async fn copy_customization_media_from_dir(
    config: &Value,
    input_dir: &FsPath,
    project: &FsPath,
) -> anyhow::Result<()> {
    let assets = project.join("app/src/main/assets");
    tokio::fs::create_dir_all(&assets).await?;
    let splash = config.get("splash").unwrap_or(&Value::Null);
    let splash_enabled = splash
        .get("image")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let splash_file = match splash
        .get("image_source")
        .and_then(Value::as_str)
        .unwrap_or("upload")
    {
        "site-logo" => "site-logo.png",
        "site-hero" => "site-hero.png",
        "upload" => "splash.png",
        _ => anyhow::bail!("unknown splash image source"),
    };
    copy_optional_asset(
        &input_dir.join("customization").join(splash_file),
        &assets.join("splash.png"),
        splash_enabled,
        "Choose a website image or upload a splash image before building",
    )
    .await?;
    copy_optional_asset(
        &input_dir.join("customization/site-logo.png"),
        &assets.join("site-logo.png"),
        splash
            .get("show_site_icon")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        "website icon is unavailable; fetch website defaults or upload an icon",
    )
    .await?;
    copy_optional_asset(
        &input_dir.join("customization/site-hero.png"),
        &assets.join("site-hero.png"),
        false,
        "website preview image is unavailable",
    )
    .await?;
    let onboarding_background = config
        .pointer("/onboarding_settings/background_image")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let background_source = input_dir.join("customization/onboarding-background.png");
    let background_destination = assets.join("onboarding-background.png");
    if onboarding_background {
        copy_optional_asset(
            &background_source,
            &background_destination,
            true,
            "Upload a screen background image before building",
        )
        .await?;
    } else if tokio::fs::try_exists(&background_destination).await? {
        tokio::fs::remove_file(background_destination).await?;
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
        copy_optional_asset(
            &input_dir.join("customization").join(&filename),
            &assets.join(&filename),
            slide.get("image").and_then(Value::as_bool).unwrap_or(false),
            &format!("Upload an image for onboarding slide {}", index + 1),
        )
        .await?;
    }
    Ok(())
}

#[cfg(feature = "local-build")]
async fn copy_optional_asset(
    source: &FsPath,
    destination: &FsPath,
    required: bool,
    missing_message: &str,
) -> anyhow::Result<()> {
    if tokio::fs::try_exists(source).await? {
        tokio::fs::copy(source, destination).await?;
    } else if required {
        anyhow::bail!("{missing_message}");
    } else if tokio::fs::try_exists(destination).await? {
        tokio::fs::remove_file(destination).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "local-build")]
    use super::copy_customization_media_from_dir;
    use super::{integration_request, render_android_project};
    use serde_json::json;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[tokio::test]
    async fn generated_onboarding_keeps_text_layers_and_selected_transition() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let project = std::env::temp_dir().join(format!(
            "alex-onboarding-template-{}-{stamp}",
            std::process::id()
        ));
        let config = json!({
            "onboarding_settings": { "slide_transition": "flip", "background_image": true },
            "onboarding": [{
                "title": "Welcome",
                "image_position": "bottom",
                "image_position_x": 120,
                "image_position_y": -5,
                "title_size": 60,
                "title_x": 101,
                "title_y": -5,
                "title_color": "invalid",
                "text_elements": [{
                    "text": "Custom \"text\" $value",
                    "x": 120,
                    "y": 2,
                    "size": 55,
                    "color": "#00AAFF",
                    "alignment": "right",
                    "bold": true
                }]
            }]
        });

        render_android_project(
            &project,
            "Sample",
            "com.example.sample",
            "https://example.com",
            config,
        )
        .await
        .unwrap();

        let generated = tokio::fs::read_to_string(
            project.join("app/src/main/java/com/example/sample/OnboardingActivity.kt"),
        )
        .await
        .unwrap();
        assert!(generated.contains("private val slideTransition = \"flip\""));
        assert!(generated.contains("layoutParams = RecyclerView.LayoutParams("));
        let page_layout_params = generated
            .split_once("layoutParams = RecyclerView.LayoutParams(")
            .unwrap()
            .1
            .split_once(')')
            .unwrap()
            .0;
        assert_eq!(
            page_layout_params
                .matches("ViewGroup.LayoutParams.MATCH_PARENT")
                .count(),
            2
        );
        assert!(generated.contains(
            "val hasCard = useCards && slide.layout != \"image\" && slide.layout != \"overlay\""
        ));
        let lines = generated.lines().map(str::trim).collect::<Vec<_>>();
        assert!(
            lines
                .windows(4)
                .any(|window| window == ["48,", "\"#232237\",", "96,", "4,"])
        );
        assert!(
            lines
                .windows(3)
                .any(|window| window == ["\"cover\",", "100,", "0,"])
        );
        assert!(generated.contains(
            "SlideText(\"Custom \\\"text\\\" \\$value\", 96, 4, 48, \"#00AAFF\", \"right\", true)"
        ));
        assert!(generated.contains("page.rotationY = position * 24f"));
        assert!(generated.contains("assets.open(\"onboarding-background.png\")"));
        let generated_splash = tokio::fs::read_to_string(
            project.join("app/src/main/java/com/example/sample/SplashActivity.kt"),
        )
        .await
        .unwrap();
        assert!(generated_splash.contains("val showOnboardingOnce = true"));
        let generated_styles =
            tokio::fs::read_to_string(project.join("app/src/main/res/values/styles.xml"))
                .await
                .unwrap();
        assert!(generated_styles.contains("Theme.MaterialComponents.Light.NoActionBar"));
        let generated_manifest =
            tokio::fs::read_to_string(project.join("app/src/main/AndroidManifest.xml"))
                .await
                .unwrap();
        assert!(generated_manifest.contains("android:roundIcon=\"@mipmap/ic_launcher\""));
        tokio::fs::remove_dir_all(project).await.unwrap();
    }

    #[cfg(feature = "local-build")]
    #[tokio::test]
    async fn includes_enabled_onboarding_screen_background_in_assets() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "alex-onboarding-background-{}-{stamp}",
            std::process::id()
        ));
        let input = root.join("input");
        let project = root.join("project");
        let customization = input.join("customization");
        tokio::fs::create_dir_all(&customization).await.unwrap();
        tokio::fs::write(
            customization.join("onboarding-background.png"),
            b"background image",
        )
        .await
        .unwrap();
        copy_customization_media_from_dir(
            &json!({"onboarding_settings":{"background_image":true}}),
            &input,
            &project,
        )
        .await
        .unwrap();
        assert_eq!(
            tokio::fs::read(project.join("app/src/main/assets/onboarding-background.png"))
                .await
                .unwrap(),
            b"background image"
        );
        tokio::fs::remove_dir_all(root).await.unwrap();
    }

    #[tokio::test]
    async fn generated_splash_honors_show_onboarding_once_setting() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let project = std::env::temp_dir().join(format!(
            "alex-onboarding-once-{}-{stamp}",
            std::process::id()
        ));
        render_android_project(
            &project,
            "Sample",
            "com.example.sample",
            "https://example.com",
            json!({ "onboarding_settings": { "show_once": false } }),
        )
        .await
        .unwrap();
        let generated_splash = tokio::fs::read_to_string(
            project.join("app/src/main/java/com/example/sample/SplashActivity.kt"),
        )
        .await
        .unwrap();
        assert!(generated_splash.contains("val showOnboardingOnce = false"));
        assert!(generated_splash.contains("if (!showOnboardingOnce) preferences.edit().remove"));
        assert!(
            generated_splash
                .contains("val showOnboarding = !showOnboardingOnce || !hasCompletedOnboarding")
        );
        tokio::fs::remove_dir_all(project).await.unwrap();
    }

    #[tokio::test]
    async fn generated_main_activity_shows_page_loading_progress() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let project =
            std::env::temp_dir().join(format!("alex-main-progress-{}-{stamp}", std::process::id()));
        render_android_project(
            &project,
            "Sample",
            "com.example.sample",
            "https://example.com",
            json!({}),
        )
        .await
        .unwrap();
        let generated = tokio::fs::read_to_string(
            project.join("app/src/main/java/com/example/sample/MainActivity.kt"),
        )
        .await
        .unwrap();
        assert!(generated.contains("webView.webChromeClient = object : WebChromeClient()"));
        assert!(generated.contains("loadingProgress.progress = newProgress"));
        assert!(generated.contains("if (newProgress >= 100) View.GONE else View.VISIBLE"));
        assert!(generated.contains("loadingProgress.visibility = View.VISIBLE"));
        assert!(generated.contains("contentDescription = \"Loading website\""));
        assert!(generated.contains("dp(5)"));
        tokio::fs::remove_dir_all(project).await.unwrap();
    }

    #[tokio::test]
    async fn generated_project_supports_overlay_pages_and_owner_api_work() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let project = std::env::temp_dir().join(format!(
            "alex-api-integrations-{}-{stamp}",
            std::process::id()
        ));
        render_android_project(
            &project,
            "Sample",
            "com.example.sample",
            "https://example.com",
            json!({
                "onboarding": [{
                    "title": "Welcome",
                    "layout": "overlay",
                    "image": true,
                    "show_skip": false,
                    "button_label": "Explore"
                }],
                "integrations": {
                    "onboarding_close": {
                        "enabled": true,
                        "endpoint": "https://api.example.com/onboarding",
                        "method": "POST",
                        "headers": {"X-Client": "sample"},
                        "body": "{\"event\":\"closed\"}",
                        "trigger": "skip"
                    },
                    "background": {
                        "enabled": true,
                        "endpoint": "https://api.example.com/sync",
                        "method": "GET",
                        "headers": {},
                        "body": "",
                        "interval_minutes": 30,
                        "wifi_only": true,
                        "charging": false
                    }
                }
            }),
        )
        .await
        .unwrap();

        let onboarding = tokio::fs::read_to_string(
            project.join("app/src/main/java/com/example/sample/OnboardingActivity.kt"),
        )
        .await
        .unwrap();
        assert!(onboarding.contains("\"overlay\","));
        let onboarding_lines = onboarding.lines().map(str::trim).collect::<Vec<_>>();
        assert!(
            onboarding_lines
                .windows(2)
                .any(|lines| lines == ["false,", "\"Explore\","])
        );
        assert!(onboarding.contains("closeApiTrigger != event"));
        assert!(onboarding.contains("BackgroundApiWorker.KEY_EVENT to event"));

        let splash = tokio::fs::read_to_string(
            project.join("app/src/main/java/com/example/sample/SplashActivity.kt"),
        )
        .await
        .unwrap();
        assert!(splash.contains("PeriodicWorkRequestBuilder<BackgroundApiWorker>("));
        assert!(splash.contains("30, TimeUnit.MINUTES"));
        assert!(splash.contains("NetworkType.UNMETERED"));

        let worker = tokio::fs::read_to_string(
            project.join("app/src/main/java/com/example/sample/BackgroundApiWorker.kt"),
        )
        .await
        .unwrap();
        assert!(worker.contains("X-ALEX-Onboarding-Event"));
        assert!(worker.contains("instanceFollowRedirects = false"));

        let gradle = tokio::fs::read_to_string(project.join("app/build.gradle.kts"))
            .await
            .unwrap();
        assert!(gradle.contains("androidx.work:work-runtime-ktx:2.9.1"));
        tokio::fs::remove_dir_all(project).await.unwrap();
    }

    #[test]
    fn api_integrations_reject_non_https_endpoints_and_unsafe_headers() {
        assert!(
            integration_request(
                Some(&json!({
                    "enabled": true,
                    "endpoint": "http://api.example.com/callback",
                    "headers": {}
                })),
                "Test API"
            )
            .is_err()
        );
        assert!(
            integration_request(
                Some(&json!({
                    "enabled": true,
                    "endpoint": "https://api.example.com/callback",
                    "headers": {"Content-Length": "5"}
                })),
                "Test API"
            )
            .is_err()
        );
    }
}
