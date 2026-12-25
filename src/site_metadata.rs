use super::*;
use std::collections::HashMap;

pub(super) struct SiteMetadata {
    pub(super) title: String,
    pub(super) description: String,
    pub(super) icon_urls: Vec<String>,
    pub(super) hero_url: Option<String>,
}

pub(super) fn is_public_ip(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => {
            let [a, b, c, _] = address.octets();
            !address.is_private()
                && !address.is_loopback()
                && !address.is_link_local()
                && !address.is_unspecified()
                && !address.is_multicast()
                && !address.is_broadcast()
                && a != 0
                && a < 224
                && !(a == 100 && (64..=127).contains(&b))
                && !(a == 192 && b == 0)
                && !(a == 192 && b == 0 && c == 2)
                && !(a == 192 && b == 88 && c == 99)
                && !(a == 198 && (b == 18 || b == 19))
                && !(a == 198 && b == 51 && c == 100)
                && !(a == 203 && b == 0 && c == 113)
        }
        IpAddr::V6(address) => {
            if let Some(mapped) = address.to_ipv4_mapped() {
                return is_public_ip(IpAddr::V4(mapped));
            }
            let segments = address.segments();
            let globally_routed_unicast = segments[0] & 0xe000 == 0x2000;
            let reserved_2001_range = segments[0] == 0x2001 && segments[1] & 0xfe00 == 0;
            globally_routed_unicast
                && segments[0] != 0x2002
                && segments[0] != 0x3fff
                && !reserved_2001_range
                && !(segments[0] == 0x2001 && segments[1] == 0x0db8)
        }
    }
}

pub(super) async fn metadata_client(url: &reqwest::Url) -> anyhow::Result<Client> {
    let host = url
        .host_str()
        .ok_or_else(|| anyhow!("website URL has no hostname"))?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| anyhow!("website URL has no valid port"))?;
    let addresses: Vec<_> = if let Ok(ip) = host.parse::<IpAddr>() {
        vec![SocketAddr::new(ip, port)]
    } else {
        tokio::net::lookup_host((host, port))
            .await
            .context("could not resolve website hostname")?
            .collect()
    };
    if addresses.is_empty() || addresses.iter().any(|address| !is_public_ip(address.ip())) {
        anyhow::bail!("website hostname must resolve only to public IP addresses");
    }
    Client::builder()
        .timeout(Duration::from_secs(12))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("A-LEX website-metadata")
        .resolve(host, addresses[0])
        .build()
        .context("could not initialize website metadata client")
}

pub(super) async fn get_site_response(
    mut url: reqwest::Url,
    same_origin_as: Option<&reqwest::Url>,
) -> anyhow::Result<(reqwest::Response, reqwest::Url)> {
    for redirects in 0..=5 {
        if !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
        {
            anyhow::bail!("website redirects must use public http or https URLs");
        }
        if let Some(origin) = same_origin_as {
            if url.scheme() != origin.scheme()
                || url.host_str() != origin.host_str()
                || url.port_or_known_default() != origin.port_or_known_default()
            {
                anyhow::bail!("website image redirects must remain on the same origin");
            }
        }
        let client = metadata_client(&url).await?;
        let response = client.get(url.clone()).send().await?;
        if !response.status().is_redirection() {
            return Ok((response, url));
        }
        if redirects == 5 {
            anyhow::bail!("website redirected too many times");
        }
        let location = response
            .headers()
            .get(header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .ok_or_else(|| anyhow!("website redirect is missing a valid location"))?;
        url = url.join(location)?;
    }
    unreachable!("redirect loop always returns or fails")
}

pub(super) fn parse_html_attributes(tag: &str) -> HashMap<String, String> {
    let bytes = tag.as_bytes();
    let mut index = 1;
    while index < bytes.len() && !bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    let mut attributes = HashMap::new();
    while index < bytes.len() {
        while index < bytes.len()
            && (bytes[index].is_ascii_whitespace() || matches!(bytes[index], b'/' | b'>'))
        {
            index += 1;
        }
        let start = index;
        while index < bytes.len()
            && !bytes[index].is_ascii_whitespace()
            && !matches!(bytes[index], b'=' | b'/' | b'>')
        {
            index += 1;
        }
        if start == index {
            break;
        }
        let key = String::from_utf8_lossy(&bytes[start..index]).to_ascii_lowercase();
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        let mut value = String::new();
        if index < bytes.len() && bytes[index] == b'=' {
            index += 1;
            while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                index += 1;
            }
            if index < bytes.len() && matches!(bytes[index], b'\'' | b'"') {
                let quote = bytes[index];
                index += 1;
                let value_start = index;
                while index < bytes.len() && bytes[index] != quote {
                    index += 1;
                }
                value = String::from_utf8_lossy(&bytes[value_start..index]).into_owned();
                index = index.saturating_add(1);
            } else {
                let value_start = index;
                while index < bytes.len()
                    && !bytes[index].is_ascii_whitespace()
                    && bytes[index] != b'>'
                {
                    index += 1;
                }
                value = String::from_utf8_lossy(&bytes[value_start..index]).into_owned();
            }
        }
        attributes.insert(key, decode_html_entities(&value));
    }
    attributes
}

pub(super) fn html_tags(html: &str, tag_name: &str) -> Vec<HashMap<String, String>> {
    let lower = html.to_ascii_lowercase();
    let needle = format!("<{tag_name}");
    let mut tags = Vec::new();
    let mut offset = 0;
    while let Some(found) = lower[offset..].find(&needle) {
        let start = offset + found;
        let after_name = start + needle.len();
        if lower
            .as_bytes()
            .get(after_name)
            .is_some_and(|byte| !byte.is_ascii_whitespace() && *byte != b'>' && *byte != b'/')
        {
            offset = after_name;
            continue;
        }
        let Some(end) = lower[after_name..].find('>') else {
            break;
        };
        let end = after_name + end;
        tags.push(parse_html_attributes(&html[start..=end]));
        offset = end + 1;
    }
    tags
}

pub(super) fn decode_html_entities(value: &str) -> String {
    value
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

pub(super) fn clean_html_text(value: &str) -> String {
    let mut text = String::with_capacity(value.len());
    let mut in_tag = false;
    for character in value.chars() {
        match character {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                text.push(' ');
            }
            _ if !in_tag => text.push(character),
            _ => {}
        }
    }
    decode_html_entities(&text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn parse_site_metadata(html: &str, page_url: &reqwest::Url) -> SiteMetadata {
    let metas = html_tags(html, "meta");
    let get_meta = |key: &str| {
        metas
            .iter()
            .find(|meta| {
                meta.get("property")
                    .or_else(|| meta.get("name"))
                    .is_some_and(|value| value.eq_ignore_ascii_case(key))
            })
            .and_then(|meta| meta.get("content"))
            .map(|value| clean_html_text(value))
            .unwrap_or_default()
    };
    let title_tag = {
        let lower = html.to_ascii_lowercase();
        lower
            .find("<title")
            .and_then(|start| lower[start..].find('>').map(|end| (start, start + end + 1)))
            .and_then(|(_, content_start)| {
                lower[content_start..]
                    .find("</title>")
                    .map(|end| clean_html_text(&html[content_start..content_start + end]))
            })
            .unwrap_or_default()
    };
    let title = [get_meta("og:title"), title_tag]
        .into_iter()
        .find(|value| !value.is_empty())
        .unwrap_or_default();
    let description = [get_meta("description"), get_meta("og:description")]
        .into_iter()
        .find(|value| !value.is_empty())
        .unwrap_or_default();
    let mut icon_urls = Vec::new();
    let mut apple_touch = Vec::new();
    for link in html_tags(html, "link") {
        let Some(href) = link.get("href").filter(|href| !href.is_empty()) else {
            continue;
        };
        let rel = link
            .get("rel")
            .map(String::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        if rel.split_whitespace().any(|rel| rel == "icon") {
            icon_urls.push(href.to_owned());
        } else if rel.contains("apple-touch-icon") {
            apple_touch.push(href.to_owned());
        }
    }
    icon_urls.extend(apple_touch);
    if let Some(favicon) = page_url.join("/favicon.ico").ok() {
        icon_urls.push(favicon.to_string());
    }
    let hero_url = get_meta("og:image");
    SiteMetadata {
        title,
        description,
        icon_urls,
        hero_url: (!hero_url.is_empty()).then_some(hero_url),
    }
}

pub(super) async fn bounded_response_bytes(
    mut response: reqwest::Response,
    limit: usize,
    context: &str,
) -> anyhow::Result<Vec<u8>> {
    response.error_for_status_ref()?;
    if response
        .content_length()
        .is_some_and(|length| length > limit as u64)
    {
        anyhow::bail!("{context} exceeds the {limit}-byte download limit");
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if body.len() + chunk.len() > limit {
            anyhow::bail!("{context} exceeds the {limit}-byte download limit");
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

pub(super) async fn download_site_image(
    candidate: &str,
    page_url: &reqwest::Url,
) -> anyhow::Result<Vec<u8>> {
    let image_url = page_url.join(candidate)?;
    if image_url.host_str() != page_url.host_str()
        || image_url.port_or_known_default() != page_url.port_or_known_default()
        || image_url.scheme() != page_url.scheme()
        || !image_url.username().is_empty()
        || image_url.password().is_some()
    {
        anyhow::bail!("website image must use the same origin as the website");
    }
    let (response, _) = get_site_response(image_url, Some(page_url)).await?;
    if response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| !value.to_ascii_lowercase().starts_with("image/"))
    {
        anyhow::bail!("website image response is not an image");
    }
    let bytes = bounded_response_bytes(response, 5 * 1024 * 1024, "website image").await?;
    image::load_from_memory(&bytes).context("website image format is not supported")?;
    Ok(bytes)
}

pub(super) async fn save_site_image(
    db: &MySqlPool,
    storage: ImageStorage,
    app_id: &str,
    image_key: &str,
    bytes: &[u8],
    max_size: u32,
) -> anyhow::Result<()> {
    let image = image::load_from_memory(bytes)?;
    let image = image.resize(max_size, max_size, FilterType::Lanczos3);
    let mut output = Cursor::new(Vec::new());
    image.write_to(&mut output, ImageFormat::Png)?;
    store_image(db, storage, app_id, image_key, output.get_ref()).await
}

pub(super) async fn sync_site_defaults(
    state: &AppState,
    app_id: &str,
    url: &str,
) -> anyhow::Result<Option<String>> {
    let page_url = reqwest::Url::parse(url)?;
    if !matches!(page_url.scheme(), "http" | "https")
        || !page_url.username().is_empty()
        || page_url.password().is_some()
    {
        anyhow::bail!("website URL must be a public http or https address");
    }
    let (response, page_url) = get_site_response(page_url, None).await?;
    let html = bounded_response_bytes(response, 2 * 1024 * 1024, "website HTML").await?;
    let html = String::from_utf8_lossy(&html);
    let metadata = parse_site_metadata(&html, &page_url);
    let mut icon_saved = false;
    let mut icon_error = None;
    for candidate in &metadata.icon_urls {
        match download_site_image(candidate, &page_url).await {
            Ok(bytes) => match save_site_image(
                &state.db,
                state.image_storage,
                app_id,
                "customization/site-logo.png",
                &bytes,
                1024,
            )
            .await
            {
                Ok(()) => {
                    icon_saved = true;
                    break;
                }
                Err(error) => icon_error = Some(error.to_string()),
            },
            Err(error) => icon_error = Some(error.to_string()),
        }
    }
    let mut hero_saved = false;
    if let Some(hero_url) = metadata.hero_url.as_deref() {
        match download_site_image(hero_url, &page_url).await {
            Ok(bytes) => match save_site_image(
                &state.db,
                state.image_storage,
                app_id,
                "customization/site-hero.png",
                &bytes,
                1600,
            )
            .await
            {
                Ok(()) => hero_saved = true,
                Err(error) => icon_error = Some(error.to_string()),
            },
            Err(error) => icon_error = Some(error.to_string()),
        }
    }
    let mut config: Value = sqlx::query_scalar("SELECT config_json FROM apps WHERE id=?")
        .bind(app_id)
        .fetch_one(&state.db)
        .await?;
    if !config.is_object() {
        config = json!({});
    }
    let previous_title = config
        .pointer("/site_metadata/title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let previous_description = config
        .pointer("/site_metadata/description")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    config["site_metadata"] = json!({
        "title": if metadata.title.is_empty() { previous_title } else { metadata.title.clone() },
        "description": if metadata.description.is_empty() { previous_description } else { metadata.description.clone() },
        "icon_available": icon_saved,
        "hero_available": hero_saved
    });
    sqlx::query("UPDATE apps SET config_json=?,icon_path=COALESCE(icon_path,?) WHERE id=?")
        .bind(config)
        .bind(
            icon_saved
                .then(|| {
                    image_reference(state.image_storage, app_id, "customization/site-logo.png")
                })
                .transpose()?,
        )
        .bind(app_id)
        .execute(&state.db)
        .await?;
    if icon_saved || hero_saved {
        return Ok(None);
    }
    Ok(Some(icon_error.unwrap_or_else(|| {
        "No supported favicon or social preview image was found.".into()
    })))
}

pub(super) async fn refresh_site_defaults(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    own_app(&state.db, &headers, &id).await?;
    let url: String = sqlx::query_scalar("SELECT url FROM apps WHERE id=?")
        .bind(&id)
        .fetch_one(&state.db)
        .await?;
    let warning = sync_site_defaults(&state, &id, &url).await?;
    Ok(Json(json!({"warning":warning})))
}

pub(super) async fn use_site_icon(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    own_app(&state.db, &headers, &id).await?;
    if load_image(
        &state.db,
        state.image_storage,
        &id,
        "customization/site-logo.png",
    )
    .await?
    .is_none()
    {
        return Err(anyhow!("fetch website defaults before selecting its icon").into());
    }
    sqlx::query("UPDATE apps SET icon_path=? WHERE id=?")
        .bind(image_reference(
            state.image_storage,
            &id,
            "customization/site-logo.png",
        )?)
        .bind(id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({"ok":true})))
}
