use anyhow::Context;
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::{any, get},
};
use reqwest::{Client, Url};
use rust_embed::RustEmbed;
use std::{env, net::SocketAddr};
use tokio::net::TcpListener;

const MAX_PROXY_BODY: usize = 105 * 1024 * 1024;

#[derive(RustEmbed)]
#[folder = "site/"]
#[exclude = "mockServiceWorker.js"]
#[exclude = "static/js/mocks*"]
struct SiteAssets;

#[derive(Clone)]
struct WebState {
    origin: Option<Url>,
    client: Client,
}

pub(super) async fn open_web() -> anyhow::Result<()> {
    open_web_at("/", Some(crate::cli_remote::api_origin()?)).await
}

pub(super) async fn open_docs() -> anyhow::Result<()> {
    open_web_at("/docs", None).await
}

pub(super) async fn open_settings_page(
    app_id: &str,
    path: &str,
    message: &str,
) -> anyhow::Result<()> {
    let target = settings_page_target(app_id, path, message)?;
    open_web_at(&target, Some(crate::cli_remote::api_origin()?)).await
}

async fn open_web_at(path: &str, origin: Option<Url>) -> anyhow::Result<()> {
    let documentation_only = origin.is_none();
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .context("could not start the local A-LEX dashboard")?;
    let address: SocketAddr = listener.local_addr()?;
    let app = Router::new()
        .route("/api/{*path}", any(proxy_api))
        .route("/static/{*path}", get(static_asset))
        .fallback(get(page))
        .with_state(WebState {
            origin,
            client: Client::builder()
                .user_agent(concat!("A-LEX/", env!("CARGO_PKG_VERSION")))
                .build()
                .context("could not initialize the local dashboard API client")?,
        });
    let local_url = format!("http://{address}{path}");
    crate::terminal::info(format!("Opening local A-LEX page at {local_url}"));
    if documentation_only {
        crate::terminal::info("Documentation works without a login or API connection.");
    } else {
        crate::terminal::info("Shared account and app data remain on the A-LEX API server.");
    }
    crate::terminal::info("Press Ctrl+C to stop the local dashboard.");
    webbrowser::open(&local_url).context("could not open the local A-LEX dashboard")?;
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
        .context("the local A-LEX dashboard stopped unexpectedly")?;
    Ok(())
}

fn settings_page_target(app_id: &str, path: &str, message: &str) -> anyhow::Result<String> {
    if app_id.is_empty()
        || app_id.len() > 64
        || !app_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        anyhow::bail!("app ID is not safe to place in a dashboard URL");
    }
    let parts: Vec<_> = path.split('/').filter(|part| !part.is_empty()).collect();
    let section = parts.first().copied().unwrap_or_default();
    let tab = match section {
        "splash" if parts.len() == 2 => "Splash",
        "onboarding" if parts.len() == 3 && parts[1].parse::<usize>().is_ok() => "Onboarding",
        "onboarding_settings" if parts.len() == 2 => "Onboarding",
        "notifications" if parts.len() == 2 => "Notifications",
        "offline" if parts.len() == 2 => "Offline",
        "icon" if parts.len() == 2 => "Icon",
        _ => anyhow::bail!("settings error did not contain a supported field path"),
    };
    let allowed_field = match section {
        "splash" => matches!(
            parts[1],
            "type" | "duration" | "image" | "image_source" | "show_site_icon" | "show_text"
        ),
        "onboarding" => matches!(
            parts[2],
            "title"
                | "description"
                | "layout"
                | "image"
                | "image_fit"
                | "image_position"
                | "text_alignment"
                | "card_color"
                | "card_radius"
                | "card_shadow"
        ),
        "onboarding_settings" => matches!(
            parts[1],
            "primary_color"
                | "secondary_color"
                | "background"
                | "button_color_source"
                | "button_color"
                | "button_text_color"
                | "button_style"
                | "button_radius"
                | "button_width"
                | "button_text_size"
                | "button_label"
                | "finish_label"
                | "button_placement"
                | "button_x"
                | "button_y"
                | "show_skip"
                | "show_once"
                | "use_cards"
        ),
        "notifications" => parts[1] == "firebase",
        "offline" => matches!(
            parts[1],
            "source"
                | "title"
                | "message"
                | "repository"
                | "branch"
                | "directory"
                | "github_token"
                | "site_zip"
        ),
        "icon" => parts[1] == "image",
        _ => false,
    };
    if !allowed_field {
        anyhow::bail!("settings error did not identify a supported field");
    }
    if section == "onboarding" && parts[1].parse::<usize>().is_ok_and(|index| index > 4) {
        anyhow::bail!("onboarding slide index is outside the supported range");
    }
    let mut target = Url::parse("http://127.0.0.1/")?;
    target.set_path(&format!("app/{app_id}"));
    target
        .query_pairs_mut()
        .append_pair("tab", tab)
        .append_pair("field", path)
        .append_pair("settingsError", message);
    Ok(format!(
        "{}?{}",
        target.path(),
        target.query().unwrap_or_default()
    ))
}

async fn page() -> Response {
    match SiteAssets::get("index.html") {
        Some(file) => asset_response("text/html; charset=utf-8", file.data.into_owned()),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn static_asset(Path(path): Path<String>) -> Response {
    let asset_path = format!("static/{path}");
    match SiteAssets::get(&asset_path) {
        Some(file) => asset_response(content_type(&asset_path), file.data.into_owned()),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

fn asset_response(content_type: &'static str, data: Vec<u8>) -> Response {
    let mut response = Response::new(Body::from(data));
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    response
}

fn content_type(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or_default() {
        "css" => "text/css; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "svg" => "image/svg+xml",
        "gif" => "image/gif",
        "png" => "image/png",
        _ => "application/octet-stream",
    }
}

async fn proxy_api(
    State(state): State<WebState>,
    Path(path): Path<String>,
    uri: Uri,
    method: Method,
    headers: HeaderMap,
    body: Body,
) -> Response {
    if state.origin.is_none() {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "The API is unavailable in documentation mode.",
        )
            .into_response();
    }
    match forward_api(&state, &path, &uri, method, &headers, body).await {
        Ok(response) => response,
        Err(error) => {
            let body = serde_json::json!({
                "error": format!("Could not reach the shared A-LEX API: {error}. Check your internet connection and any Windows firewall prompt; the CLI does not change PowerShell or firewall policy.")
            });
            (StatusCode::BAD_GATEWAY, axum::Json(body)).into_response()
        }
    }
}

async fn forward_api(
    state: &WebState,
    path: &str,
    uri: &Uri,
    method: Method,
    headers: &HeaderMap,
    body: Body,
) -> anyhow::Result<Response> {
    if path.split('/').any(|segment| matches!(segment, "." | "..")) {
        anyhow::bail!("invalid API path");
    }
    let origin = state
        .origin
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("the API is unavailable in documentation mode"))?;
    let mut url = origin.join("api/")?;
    url.path_segments_mut()
        .map_err(|_| anyhow::anyhow!("configured API origin cannot be used as a URL base"))?
        .pop_if_empty()
        .extend(path.split('/'));
    url.set_query(uri.query());
    let mut request = state.client.request(method, url);
    if let Some(value) = headers.get(header::CONTENT_TYPE) {
        request = request.header(header::CONTENT_TYPE, value);
    }
    if let Some(value) = headers.get(header::COOKIE) {
        request = request.header(header::COOKIE, value);
    }
    let bytes = to_bytes(body, MAX_PROXY_BODY).await?;
    if !bytes.is_empty() {
        request = request.body(bytes);
    }
    let upstream = request.send().await.context("network request failed")?;
    let status = upstream.status();
    let headers = upstream.headers().clone();
    let bytes = upstream
        .bytes()
        .await
        .context("could not read API response")?;
    let mut response = Response::new(Body::from(bytes));
    *response.status_mut() = StatusCode::from_u16(status.as_u16())?;
    for name in [
        header::CONTENT_TYPE,
        header::CONTENT_DISPOSITION,
        header::CACHE_CONTROL,
    ] {
        if let Some(value) = headers.get(&name) {
            response.headers_mut().insert(name, value.clone());
        }
    }
    if let Some(cookie) = headers.get(header::SET_COOKIE) {
        let cookie = cookie
            .to_str()
            .context("API returned an invalid session cookie")?
            .split(';')
            .filter(|attribute| !attribute.trim().eq_ignore_ascii_case("secure"))
            .collect::<Vec<_>>()
            .join(";");
        response.headers_mut().insert(
            header::SET_COOKIE,
            HeaderValue::from_str(&cookie).context("API returned an invalid session cookie")?,
        );
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Bytes;
    use axum::routing::any;

    #[test]
    fn local_asset_content_types_cover_dashboard_files() {
        assert_eq!(
            content_type("static/css/app.css"),
            "text/css; charset=utf-8"
        );
        assert_eq!(
            content_type("static/js/app.js"),
            "text/javascript; charset=utf-8"
        );
        assert_eq!(content_type("static/gifs/build.gif"), "image/gif");
    }

    #[test]
    fn settings_page_target_selects_the_matching_app_tab_and_field() {
        assert_eq!(
            settings_page_target(
                "app-123",
                "/offline/repository",
                "enter a GitHub repository URL",
            )
            .unwrap(),
            "/app/app-123?tab=Offline&field=%2Foffline%2Frepository&settingsError=enter+a+GitHub+repository+URL"
        );
        assert!(
            settings_page_target("app-123", "/offline/../repository", "invalid value").is_err()
        );
        assert!(settings_page_target("../app", "/offline/repository", "invalid value").is_err());
        assert!(
            settings_page_target(
                "app-123",
                "/onboarding_settings/show_once",
                "choose a setting"
            )
            .unwrap()
            .contains("field=%2Fonboarding_settings%2Fshow_once")
        );
    }

    #[test]
    fn proxy_path_rejects_traversal_segments() {
        let contains_traversal =
            |path: &str| path.split('/').any(|segment| matches!(segment, "." | ".."));
        assert!(contains_traversal("../login"));
        assert!(contains_traversal("apps/../login"));
        assert!(!contains_traversal("apps/abc"));
    }

    #[tokio::test]
    async fn api_proxy_preserves_request_and_makes_session_cookie_local() {
        async fn echo_request(
            uri: Uri,
            method: Method,
            headers: HeaderMap,
            body: Bytes,
        ) -> Response {
            let cookie = headers
                .get(header::COOKIE)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default();
            let echoed = format!(
                "{}|{method}|{cookie}|{}",
                uri.path(),
                String::from_utf8_lossy(&body)
            );
            let mut response = (StatusCode::CREATED, echoed).into_response();
            response.headers_mut().insert(
                header::SET_COOKIE,
                HeaderValue::from_static(
                    "alex_session=test; Path=/; HttpOnly; SameSite=Lax; Secure",
                ),
            );
            response
        }

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, Router::new().route("/{*path}", any(echo_request)))
                .await
                .unwrap();
        });
        let state = WebState {
            origin: Some(Url::parse(&format!("http://{address}/")).unwrap()),
            client: Client::new(),
        };
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("alex_session=browser"),
        );
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        let uri = Uri::from_static("/api/apps?limit=1");
        let response = forward_api(
            &state,
            "apps",
            &uri,
            Method::PATCH,
            &headers,
            Body::from("payload"),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::CREATED);
        assert_eq!(
            response.headers()[header::SET_COOKIE],
            "alex_session=test; Path=/; HttpOnly; SameSite=Lax"
        );
        let response_body = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(
            String::from_utf8(response_body.to_vec()).unwrap(),
            "/api/apps|PATCH|alex_session=browser|payload"
        );
        server.abort();
    }

    #[tokio::test]
    async fn documentation_mode_does_not_proxy_api_requests() {
        let response = proxy_api(
            State(WebState {
                origin: None,
                client: Client::new(),
            }),
            Path("me".to_owned()),
            Uri::from_static("/api/me"),
            Method::GET,
            HeaderMap::new(),
            Body::empty(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }
}
