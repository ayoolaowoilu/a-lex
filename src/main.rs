use anyhow::{Context, anyhow};
use axum::{
    Json, Router,
    body::Body,
    extract::{DefaultBodyLimit, Multipart, Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{
        IntoResponse, Response, Sse,
        sse::{Event, KeepAlive},
    },
    routing::{delete, get, post},
};
use axum_extra::extract::cookie::Cookie;
use clap::{Parser, Subcommand};
use futures_util::{Stream, StreamExt, TryStreamExt};
use image::{GrayImage, ImageBuffer, ImageFormat, Luma, Rgba, imageops::FilterType};
use minijinja::Environment;
use qrcode::{QrCode, types::Color};
use reqwest::Client;
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use rust_embed::RustEmbed;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{MySqlPool, Row, mysql::MySqlPoolOptions};
use std::{
    collections::HashMap,
    convert::Infallible,
    env,
    io::IsTerminal,
    io::{Cursor, Read},
    net::{IpAddr, SocketAddr},
    path::{Path as FsPath, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
    sync::broadcast,
};
use tokio_stream::wrappers::BroadcastStream;
use uuid::Uuid;
use zip::ZipArchive;

mod storage;

mod android_project;
mod cli;
mod cli_user;
mod offline;
mod site_metadata;

use storage::{ImageStorage, image_reference, load_image, store_image};

use android_project::*;
use cli::*;
use cli_user::cli_user;
use offline::*;
use site_metadata::*;

#[derive(RustEmbed)]
#[folder = "site/"]
struct SiteAssets;

#[derive(Clone)]
struct AppState {
    db: MySqlPool,
    image_storage: ImageStorage,
    http: Client,
    build_events: broadcast::Sender<String>,
    build_logs: Arc<Mutex<HashMap<String, Vec<String>>>>,
}

#[derive(Debug)]
struct ApiError(anyhow::Error);

impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(error: E) -> Self {
        Self(error.into())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let detail = self.0.to_string();
        let (status, message) = if self.0.downcast_ref::<sqlx::Error>().is_some() {
            eprintln!("request failed: {:#}", self.0);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal server error".to_owned(),
            )
        } else if detail == "authentication required"
            || detail == "session expired; please log in again"
            || detail == "invalid email or password"
        {
            (StatusCode::UNAUTHORIZED, detail)
        } else if detail == "email already registered; log in instead" {
            (StatusCode::CONFLICT, detail)
        } else if detail == "cannot delete a build while it is in progress" {
            (StatusCode::CONFLICT, detail)
        } else if detail.ends_with("not found") {
            (StatusCode::NOT_FOUND, detail)
        } else {
            (StatusCode::BAD_REQUEST, detail)
        };
        (status, Json(json!({"error": message}))).into_response()
    }
}

type ApiResult<T> = Result<T, ApiError>;

#[derive(Deserialize)]
struct Credentials {
    email: String,
    password: String,
}

#[derive(Deserialize)]
struct NewApp {
    name: String,
    package: String,
    url: String,
    description: Option<String>,
}

#[derive(Deserialize)]
struct AppUpdate {
    name: Option<String>,
    package: Option<String>,
    url: Option<String>,
    config_json: Option<Value>,
    github_token: Option<String>,
    #[serde(default)]
    clear_github_token: bool,
}

#[derive(Serialize)]
struct AppRecord {
    id: String,
    name: String,
    package: String,
    url: String,
    verified: bool,
    verify_token: Option<String>,
    verify_file: Option<String>,
    icon_path: Option<String>,
    config_json: Option<Value>,
    github_token_set: bool,
    created_at: String,
    last_build_status: Option<String>,
    apk_path: Option<String>,
    qr_path: Option<String>,
    last_build_id: Option<String>,
}

#[derive(Serialize)]
struct BuildRecord {
    id: String,
    status: String,
    created_at: String,
    has_apk: bool,
    has_qr: bool,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();
    let cli = Cli::parse();
    print_cli_banner();
    let (state, _) = make_state().await?;
    match cli.command.unwrap_or(CommandLine::Serve) {
        CommandLine::Serve => serve(state).await,
        CommandLine::Init { url, name, package } => {
            let user_id = cli_user(&state.db).await?;
            let metadata_url = url.clone();
            let id = create_app(
                &state.db,
                &user_id,
                NewApp {
                    name,
                    package,
                    url,
                    description: None,
                },
            )
            .await?;
            if let Err(error) = sync_site_defaults(&state, &id, &metadata_url).await {
                eprintln!("Website defaults could not be fetched: {error:#}");
            }
            let row = sqlx::query("SELECT url,verify_file,verify_token FROM apps WHERE id=?")
                .bind(&id)
                .fetch_one(&state.db)
                .await?;
            let app_url: String = row.try_get("url")?;
            let verify_file: String = row.try_get("verify_file")?;
            let verify_token: String = row.try_get("verify_token")?;
            println!(
                "{}",
                cli_verification_instructions(&id, &app_url, &verify_file, &verify_token)?
            );
            Ok(())
        }
        CommandLine::Verify { app_id } => {
            let ok = check_verification(&state, &app_id).await?;
            println!(
                "{}",
                if ok {
                    "Ownership verified."
                } else {
                    "Ownership verification failed."
                }
            );
            if !ok {
                std::process::exit(1);
            }
            Ok(())
        }
        CommandLine::Build { app_id } => {
            let build_id = run_build(&state, &app_id).await?;
            println!("Build {build_id} completed.");
            Ok(())
        }
        CommandLine::Icon { app_id, src } => {
            save_icon(&state.db, state.image_storage, &app_id, &src).await?;
            println!("Icon saved.");
            Ok(())
        }
    }
}

async fn make_state() -> anyhow::Result<(AppState, broadcast::Receiver<String>)> {
    let image_storage = ImageStorage::from_env()?;
    let url =
        env::var("DATABASE_URL").unwrap_or_else(|_| "mysql://user:pass@localhost/alex".to_owned());
    let db = MySqlPoolOptions::new()
        .max_connections(10)
        .connect(&url)
        .await
        .context("could not connect to MySQL; configure DATABASE_URL in .env")?;
    migrate(&db).await?;
    let http = Client::builder()
        .timeout(Duration::from_secs(12))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("A-LEX/0.1 ownership-check")
        .build()?;
    let (build_events, receiver) = broadcast::channel(256);
    Ok((
        AppState {
            db,
            image_storage,
            http,
            build_events,
            build_logs: Arc::new(Mutex::new(HashMap::new())),
        },
        receiver,
    ))
}

async fn migrate(db: &MySqlPool) -> anyhow::Result<()> {
    for sql in [
        "CREATE TABLE IF NOT EXISTS users (id CHAR(36) PRIMARY KEY, email VARCHAR(255) UNIQUE NOT NULL, password_hash VARCHAR(255) NOT NULL, created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP)",
        "CREATE TABLE IF NOT EXISTS apps (id CHAR(36) PRIMARY KEY, user_id CHAR(36) NOT NULL, name VARCHAR(100) NOT NULL, package VARCHAR(255) NOT NULL, url VARCHAR(500) NOT NULL, verified TINYINT(1) DEFAULT 0, verify_token VARCHAR(255), verify_file VARCHAR(255), icon_path VARCHAR(500), config_json JSON, github_token_enc TEXT NULL, created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP, FOREIGN KEY (user_id) REFERENCES users(id))",
        "CREATE TABLE IF NOT EXISTS builds (id CHAR(36) PRIMARY KEY, app_id CHAR(36) NOT NULL, apk_path VARCHAR(500), aab_path VARCHAR(500), qr_path VARCHAR(500), status ENUM('pending','building','success','failed') DEFAULT 'pending', error TEXT, created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP, FOREIGN KEY (app_id) REFERENCES apps(id))",
        "CREATE TABLE IF NOT EXISTS sessions (token CHAR(36) PRIMARY KEY, user_id CHAR(36) NOT NULL, expires_at TIMESTAMP NOT NULL, FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE)",
        "CREATE TABLE IF NOT EXISTS app_images (app_id CHAR(36) NOT NULL, image_key VARCHAR(64) NOT NULL, compressed_data LONGBLOB NOT NULL, updated_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP, PRIMARY KEY (app_id,image_key), FOREIGN KEY (app_id) REFERENCES apps(id) ON DELETE CASCADE)",
    ] {
        sqlx::query(sql).execute(db).await?;
    }
    let has_token_column: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM information_schema.columns WHERE table_schema=DATABASE() AND table_name='apps' AND column_name='github_token_enc'",
    )
    .fetch_one(db)
    .await?;
    if has_token_column == 0 {
        sqlx::query("ALTER TABLE apps ADD COLUMN github_token_enc TEXT NULL")
            .execute(db)
            .await?;
    }
    Ok(())
}

async fn serve(state: AppState) -> anyhow::Result<()> {
    let app = Router::new()
        .route("/api/register", post(register))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/me", get(me))
        .route("/api/apps", get(list_apps).post(new_app))
        .route(
            "/api/apps/{id}",
            get(get_app).patch(update_app).delete(delete_app),
        )
        .route(
            "/api/apps/{id}/verification-file",
            get(download_verification_file),
        )
        .route("/api/apps/{id}/icon", get(get_icon).post(upload_icon))
        .route("/api/apps/{id}/icon/use-site", post(use_site_icon))
        .route("/api/apps/{id}/site-defaults", post(refresh_site_defaults))
        .route(
            "/api/apps/{id}/media/{name}",
            get(get_customization_media).post(upload_customization_media),
        )
        .route("/api/apps/{id}/offline-site", post(upload_offline_site))
        .route("/api/apps/{id}/firebase", post(upload_firebase))
        .route("/api/apps/{id}/verify", post(verify_app))
        .route("/api/apps/{id}/build", post(start_build))
        .route("/api/apps/{id}/builds", get(build_history))
        .route("/api/builds/{id}", delete(delete_build))
        .route("/api/builds/{id}/events", get(build_events))
        .route("/api/builds/{id}/download", get(download_build))
        .route("/api/builds/{id}/qr", get(download_qr))
        .route("/static/{*path}", get(static_asset))
        .fallback(get(page))
        .layer(DefaultBodyLimit::max(52 * 1024 * 1024))
        .layer(tower_http::trace::TraceLayer::new_for_http())
        .with_state(state);
    let address: SocketAddr = env::var("ALEX_LISTEN")
        .unwrap_or_else(|_| "127.0.0.1:8080".into())
        .parse()?;
    let listener = tokio::net::TcpListener::bind(address).await?;
    println!("A-LEX dashboard: http://{address}");
    axum::serve(listener, app).await?;
    Ok(())
}

async fn page(uri: axum::http::Uri) -> Response {
    if uri.path().starts_with("/api/") {
        return StatusCode::NOT_FOUND.into_response();
    }
    let requested = uri.path().trim_start_matches('/');
    let filename = if requested.is_empty() {
        "index.html"
    } else if requested.ends_with('/') {
        "index.html"
    } else {
        requested
    };
    match SiteAssets::get(filename) {
        Some(file) => embedded_response(filename, file.data.into_owned()),
        None => match SiteAssets::get("index.html") {
            Some(file) => embedded_response("index.html", file.data.into_owned()),
            None => StatusCode::NOT_FOUND.into_response(),
        },
    }
}

async fn static_asset(Path(path): Path<String>) -> Response {
    let asset_path = format!("static/{path}");
    match SiteAssets::get(&asset_path) {
        Some(file) => embedded_response(&asset_path, file.data.into_owned()),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

fn embedded_response(path: &str, data: Vec<u8>) -> Response {
    let mime = match FsPath::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
    {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "svg" => "image/svg+xml",
        "gif" => "image/gif",
        "png" => "image/png",
        "json" => "application/json",
        _ => "application/octet-stream",
    };
    (
        [(header::CONTENT_TYPE, HeaderValue::from_static(mime))],
        Body::from(data),
    )
        .into_response()
}

async fn register(
    State(state): State<AppState>,
    Json(body): Json<Credentials>,
) -> ApiResult<Response> {
    validate_credentials(&body)?;
    let email = body.email.trim().to_lowercase();
    let already_registered: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM users WHERE email=?)")
            .bind(&email)
            .fetch_one(&state.db)
            .await?;
    if already_registered {
        return Err(anyhow!("email already registered; log in instead").into());
    }
    let hash = bcrypt::hash(body.password, bcrypt::DEFAULT_COST)?;
    let id = Uuid::new_v4().to_string();
    let result = sqlx::query("INSERT INTO users (id,email,password_hash) VALUES (?,?,?)")
        .bind(&id)
        .bind(&email)
        .bind(hash)
        .execute(&state.db)
        .await;
    if let Err(error) = result {
        if is_duplicate_email(&error) {
            return Err(anyhow!("email already registered; log in instead").into());
        }
        return Err(error.into());
    }
    create_session_response(&state.db, &id).await
}

fn is_duplicate_email(error: &sqlx::Error) -> bool {
    error.as_database_error().is_some_and(|database_error| {
        is_duplicate_email_details(database_error.code().as_deref(), database_error.message())
    })
}

fn is_duplicate_email_details(code: Option<&str>, message: &str) -> bool {
    code == Some("1062") && message.to_ascii_lowercase().contains("email")
}

async fn login(
    State(state): State<AppState>,
    Json(body): Json<Credentials>,
) -> ApiResult<Response> {
    let row = sqlx::query("SELECT id,password_hash FROM users WHERE email=?")
        .bind(body.email.trim().to_lowercase())
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| anyhow!("invalid email or password"))?;
    let id: String = row.try_get("id")?;
    let hash: String = row.try_get("password_hash")?;
    if !bcrypt::verify(body.password, &hash)? {
        return Err(anyhow!("invalid email or password").into());
    }
    create_session_response(&state.db, &id).await
}

async fn logout(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Response> {
    if let Some(token) = session_token(&headers) {
        sqlx::query("DELETE FROM sessions WHERE token=?")
            .bind(token)
            .execute(&state.db)
            .await?;
    }
    let mut response = Json(json!({"ok":true})).into_response();
    let secure = if env::var("ALEX_COOKIE_SECURE").as_deref() == Ok("true") {
        "; Secure"
    } else {
        ""
    };
    let expired = format!("alex_session=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{secure}");
    response
        .headers_mut()
        .insert(header::SET_COOKIE, HeaderValue::from_str(&expired)?);
    Ok(response)
}

async fn me(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let id = require_user(&state.db, &headers).await?;
    let email: String = sqlx::query_scalar("SELECT email FROM users WHERE id=?")
        .bind(&id)
        .fetch_one(&state.db)
        .await?;
    Ok(Json(json!({"id":id,"email":email})))
}

fn validate_credentials(body: &Credentials) -> anyhow::Result<()> {
    if !body.email.contains('@') || body.email.len() > 255 || body.password.len() < 10 {
        anyhow::bail!("enter a valid email and a password of at least 10 characters");
    }
    Ok(())
}

async fn create_session_response(db: &MySqlPool, user_id: &str) -> ApiResult<Response> {
    let token = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO sessions (token,user_id,expires_at) VALUES (?,?,DATE_ADD(NOW(), INTERVAL 30 DAY))").bind(&token).bind(user_id).execute(db).await?;
    let mut response = Json(json!({"ok":true})).into_response();
    let secure = if env::var("ALEX_COOKIE_SECURE").as_deref() == Ok("true") {
        "; Secure"
    } else {
        ""
    };
    let cookie =
        format!("alex_session={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age=2592000{secure}");
    response
        .headers_mut()
        .insert(header::SET_COOKIE, HeaderValue::from_str(&cookie)?);
    Ok(response)
}

fn session_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .find_map(|part| {
            let cookie = Cookie::parse(part.trim().to_owned()).ok()?;
            (cookie.name() == "alex_session").then(|| cookie.value().to_owned())
        })
}

async fn require_user(db: &MySqlPool, headers: &HeaderMap) -> anyhow::Result<String> {
    let token = session_token(headers).ok_or_else(|| anyhow!("authentication required"))?;
    sqlx::query_scalar("SELECT user_id FROM sessions WHERE token=? AND expires_at>NOW()")
        .bind(token)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| anyhow!("session expired; please log in again"))
}

async fn list_apps(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let user_id = require_user(&state.db, &headers).await?;
    let rows = sqlx::query("SELECT id FROM apps WHERE user_id=? ORDER BY created_at DESC")
        .bind(user_id)
        .fetch_all(&state.db)
        .await?;
    let ids = rows
        .iter()
        .map(|row| row.try_get::<String, _>("id"))
        .collect::<Result<Vec<_>, _>>()?;
    let _: Vec<()> = futures_util::stream::iter(ids.iter().cloned())
        .map(|id| {
            let state = state.clone();
            async move {
                check_verification(&state, &id).await?;
                Ok::<(), anyhow::Error>(())
            }
        })
        .buffer_unordered(8)
        .try_collect()
        .await?;
    let mut apps = Vec::new();
    for id in ids {
        if let Some(app) = load_app(&state.db, &id).await? {
            apps.push(serde_json::to_value(app)?);
        }
    }
    Ok(Json(json!({"apps":apps})))
}

async fn new_app(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<NewApp>,
) -> ApiResult<Json<Value>> {
    let user_id = require_user(&state.db, &headers).await?;
    let website_url = body.url.clone();
    let id = create_app(&state.db, &user_id, body).await?;
    let warning = match sync_site_defaults(&state, &id, &website_url).await {
        Ok(warning) => warning,
        Err(error) => {
            let message = format!("{error:#}");
            eprintln!("could not fetch website defaults for app {id}: {message}");
            Some(format!(
                "The app was created, but website defaults could not be fetched: {message}"
            ))
        }
    };
    Ok(Json(json!({"id":id,"metadata_warning":warning})))
}

async fn create_app(db: &MySqlPool, user_id: &str, body: NewApp) -> anyhow::Result<String> {
    if body.name.trim().is_empty()
        || body.name.len() > 100
        || body.name.chars().any(char::is_control)
    {
        anyhow::bail!("app name must be 1–100 characters and contain no control characters");
    }
    if !valid_package(&body.package) {
        anyhow::bail!(
            "package must be a valid reverse-domain identifier, such as com.example.site"
        );
    }
    if body.description.as_ref().is_some_and(|description| {
        description.len() > 500 || description.chars().any(char::is_control)
    }) {
        anyhow::bail!("app description must be at most 500 characters");
    }
    let parsed = reqwest::Url::parse(&body.url).context("URL must be absolute")?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        anyhow::bail!("URL must use http or https");
    }
    let id = Uuid::new_v4().to_string();
    let token = Uuid::new_v4().simple().to_string();
    let file = format!("alex-verify-{token}.txt");
    sqlx::query("INSERT INTO apps (id,user_id,name,package,url,verify_token,verify_file,config_json) VALUES (?,?,?,?,?,?,?,?)")
        .bind(&id).bind(user_id).bind(body.name.trim()).bind(body.package).bind(parsed.to_string()).bind(token)
        .bind(file).bind(json!({"splash":{"type":"static","duration":1800,"image":false,"show_text":false,"show_site_icon":false},"site_metadata":{"title":body.name.trim(),"description":body.description.unwrap_or_default(),"icon_available":false,"hero_available":false},"onboarding":[],"notifications":false,"offline":{"source":"fallback","title":"You're offline","message":"Reconnect to the internet and try again."}}))
        .execute(db).await?;
    Ok(id)
}

async fn get_app(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    own_app(&state.db, &headers, &id).await?;
    let app = load_app(&state.db, &id)
        .await?
        .ok_or_else(|| anyhow!("app not found"))?;
    Ok(Json(serde_json::to_value(app)?))
}

async fn update_app(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<AppUpdate>,
) -> ApiResult<Json<Value>> {
    own_app(&state.db, &headers, &id).await?;
    if let Some(config) = body.config_json.as_ref() {
        validate_offline_config(config)?;
    }
    let encrypted_github_token = if let Some(token) = body.github_token.as_deref() {
        let token = token.trim();
        if token.is_empty() || token.len() > 512 || token.chars().any(char::is_control) {
            return Err(anyhow!("GitHub token must be 1–512 characters").into());
        }
        Some(encrypt_github_token(token)?)
    } else {
        None
    };
    if let Some(name) = body.name {
        if name.trim().is_empty() || name.len() > 100 || name.chars().any(char::is_control) {
            return Err(anyhow!(
                "app name must be 1–100 characters and contain no control characters"
            )
            .into());
        }
        sqlx::query("UPDATE apps SET name=? WHERE id=?")
            .bind(name.trim())
            .bind(&id)
            .execute(&state.db)
            .await?;
    }
    if let Some(package) = body.package {
        if !valid_package(&package) {
            return Err(anyhow!("invalid package identifier").into());
        }
        sqlx::query("UPDATE apps SET package=? WHERE id=?")
            .bind(package)
            .bind(&id)
            .execute(&state.db)
            .await?;
    }
    if let Some(url) = body.url {
        let parsed = reqwest::Url::parse(&url)?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(anyhow!("URL must use http or https").into());
        }
        sqlx::query("UPDATE apps SET url=? WHERE id=?")
            .bind(parsed.to_string())
            .bind(&id)
            .execute(&state.db)
            .await?;
    }
    if let Some(config) = body.config_json {
        sqlx::query("UPDATE apps SET config_json=? WHERE id=?")
            .bind(config)
            .bind(&id)
            .execute(&state.db)
            .await?;
    }
    if body.clear_github_token {
        sqlx::query("UPDATE apps SET github_token_enc=NULL WHERE id=?")
            .bind(&id)
            .execute(&state.db)
            .await?;
    } else if let Some(encrypted) = encrypted_github_token {
        sqlx::query("UPDATE apps SET github_token_enc=? WHERE id=?")
            .bind(encrypted)
            .bind(&id)
            .execute(&state.db)
            .await?;
    }
    Ok(Json(json!({"ok":true})))
}

async fn delete_app(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    own_app(&state.db, &headers, &id).await?;
    sqlx::query("DELETE FROM builds WHERE app_id=?")
        .bind(&id)
        .execute(&state.db)
        .await?;
    sqlx::query("DELETE FROM apps WHERE id=?")
        .bind(id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({"ok":true})))
}

async fn own_app(db: &MySqlPool, headers: &HeaderMap, id: &str) -> anyhow::Result<String> {
    let user = require_user(db, headers).await?;
    let found: Option<String> = sqlx::query_scalar("SELECT id FROM apps WHERE id=? AND user_id=?")
        .bind(id)
        .bind(&user)
        .fetch_optional(db)
        .await?;
    found.ok_or_else(|| anyhow!("app not found"))
}

fn valid_package(package: &str) -> bool {
    package.len() <= 255
        && package.split('.').count() >= 2
        && package.split('.').all(|part| {
            !part.is_empty()
                && part
                    .chars()
                    .enumerate()
                    .all(|(i, c)| c.is_ascii_alphanumeric() || (c == '_' && i > 0))
                && part.chars().next().unwrap_or('0').is_ascii_alphabetic()
        })
}

async fn load_app(db: &MySqlPool, id: &str) -> anyhow::Result<Option<AppRecord>> {
    let row = sqlx::query("SELECT a.id,a.name,a.package,a.url,a.verified,a.verify_token,a.verify_file,a.icon_path,a.config_json,a.github_token_enc,CAST(a.created_at AS CHAR) AS created_at,b.status AS last_build_status,b.apk_path,b.qr_path,b.id AS last_build_id FROM apps a LEFT JOIN builds b ON b.app_id=a.id AND b.id=(SELECT b2.id FROM builds b2 WHERE b2.app_id=a.id ORDER BY b2.created_at DESC,b2.id DESC LIMIT 1) WHERE a.id=?")
        .bind(id).fetch_optional(db).await?;
    row.map(|r| {
        Ok(AppRecord {
            id: r.try_get("id")?,
            name: r.try_get("name")?,
            package: r.try_get("package")?,
            url: r.try_get("url")?,
            verified: r.try_get::<i8, _>("verified")? != 0,
            verify_token: r.try_get("verify_token")?,
            verify_file: r.try_get("verify_file")?,
            icon_path: r.try_get("icon_path")?,
            config_json: r.try_get("config_json")?,
            github_token_set: r
                .try_get::<Option<String>, _>("github_token_enc")?
                .is_some(),
            created_at: r.try_get("created_at")?,
            last_build_status: r.try_get("last_build_status")?,
            apk_path: r.try_get("apk_path")?,
            qr_path: r.try_get("qr_path")?,
            last_build_id: r.try_get("last_build_id")?,
        })
    })
    .transpose()
}

async fn verify_app(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    own_app(&state.db, &headers, &id).await?;
    let verified = check_verification(&state, &id).await?;
    Ok(Json(json!({"verified":verified})))
}

async fn download_verification_file(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    own_app(&state.db, &headers, &id).await?;
    let row = sqlx::query("SELECT verify_file,verify_token FROM apps WHERE id=?")
        .bind(id)
        .fetch_one(&state.db)
        .await?;
    let filename: String = row.try_get("verify_file")?;
    let token: String = row.try_get("verify_token")?;
    Ok(verification_file_response(&filename, &token)?)
}

fn verification_file_response(filename: &str, token: &str) -> anyhow::Result<Response> {
    let token_part = filename
        .strip_prefix("alex-verify-")
        .and_then(|value| value.strip_suffix(".txt"))
        .ok_or_else(|| anyhow!("verification filename is invalid"))?;
    if token_part.len() != 32 || !token_part.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        anyhow::bail!("verification filename is invalid");
    }
    let mut response = (
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        Body::from(token.to_owned()),
    )
        .into_response();
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))?,
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

async fn check_verification(state: &AppState, id: &str) -> anyhow::Result<bool> {
    let row = sqlx::query("SELECT url,verify_token,verify_file FROM apps WHERE id=?")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| anyhow!("app not found"))?;
    let url: String = row.try_get("url")?;
    let token: String = row.try_get("verify_token")?;
    let file: String = row.try_get("verify_file")?;
    let base = reqwest::Url::parse(&url)?;
    let target = base.join(&format!("/{file}"))?;
    let verified = match state.http.get(target).send().await {
        Ok(mut response) if response.status().is_success() => {
            let mut body = Vec::new();
            let mut matches = false;
            loop {
                match response.chunk().await {
                    Ok(Some(chunk)) if body.len() + chunk.len() <= 1024 => {
                        body.extend_from_slice(&chunk);
                    }
                    Ok(Some(_)) | Err(_) => break,
                    Ok(None) => {
                        matches = std::str::from_utf8(&body)
                            .map(|content| content == token)
                            .unwrap_or(false);
                        break;
                    }
                }
            }
            matches
        }
        _ => false,
    };
    sqlx::query("UPDATE apps SET verified=? WHERE id=?")
        .bind(verified)
        .bind(id)
        .execute(&state.db)
        .await?;
    Ok(verified)
}

async fn upload_icon(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    mut multipart: Multipart,
) -> ApiResult<Json<Value>> {
    own_app(&state.db, &headers, &id).await?;
    while let Some(field) = multipart.next_field().await? {
        if field.name() == Some("icon") {
            let data = field.bytes().await?;
            let image =
                image::load_from_memory(&data).context("uploaded icon is not a supported image")?;
            let image = image.resize_to_fill(1024, 1024, FilterType::Lanczos3);
            let mut output = Cursor::new(Vec::new());
            image.write_to(&mut output, ImageFormat::Png)?;
            store_image(
                &state.db,
                state.image_storage,
                &id,
                "icon.png",
                output.get_ref(),
            )
            .await?;
            sqlx::query("UPDATE apps SET icon_path=? WHERE id=?")
                .bind(image_reference(state.image_storage, &id, "icon.png")?)
                .bind(id)
                .execute(&state.db)
                .await?;
            return Ok(Json(json!({"ok":true})));
        }
    }
    Err(anyhow!("multipart form must include an icon file").into())
}

async fn get_icon(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    own_app(&state.db, &headers, &id).await?;
    let path: Option<String> = sqlx::query_scalar("SELECT icon_path FROM apps WHERE id=?")
        .bind(&id)
        .fetch_one(&state.db)
        .await?;
    let path = path.ok_or_else(|| anyhow!("app icon not found"))?;
    let bytes = if let Some(image_key) = path.strip_prefix("mysql:") {
        load_image(&state.db, state.image_storage, &id, image_key)
            .await?
            .ok_or_else(|| anyhow!("app icon not found"))?
    } else {
        let image_key = if path.ends_with("site-logo.png") {
            "customization/site-logo.png"
        } else {
            "icon.png"
        };
        match load_image(&state.db, state.image_storage, &id, image_key).await? {
            Some(bytes) => bytes,
            None => tokio::fs::read(path).await?,
        }
    };
    Ok(([(header::CONTENT_TYPE, "image/png")], bytes).into_response())
}

fn customization_media_name(name: &str) -> anyhow::Result<String> {
    match name {
        "splash" => Ok("splash.png".to_owned()),
        "site-logo" => Ok("site-logo.png".to_owned()),
        "site-hero" => Ok("site-hero.png".to_owned()),
        _ => {
            let index = name
                .strip_prefix("slide-")
                .and_then(|value| value.parse::<usize>().ok())
                .filter(|index| *index < 5)
                .ok_or_else(|| anyhow!("unknown customization image"))?;
            Ok(format!("slide-{index}.png"))
        }
    }
}

async fn upload_customization_media(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((id, name)): Path<(String, String)>,
    mut multipart: Multipart,
) -> ApiResult<Json<Value>> {
    own_app(&state.db, &headers, &id).await?;
    let filename = customization_media_name(&name)?;
    let mut image_data = None;
    while let Some(field) = multipart.next_field().await? {
        if field.name() == Some("image") {
            let bytes = field.bytes().await?;
            if bytes.is_empty() || bytes.len() > 10 * 1024 * 1024 {
                return Err(anyhow!("image must be between 1 byte and 10 MB").into());
            }
            image_data = Some(bytes);
            break;
        }
    }
    let image_data =
        image_data.ok_or_else(|| anyhow!("multipart form must include an image file"))?;
    let image =
        image::load_from_memory(&image_data).context("uploaded file is not a supported image")?;
    let mut output = Cursor::new(Vec::new());
    image
        .resize(1600, 1600, FilterType::Lanczos3)
        .write_to(&mut output, ImageFormat::Png)?;
    store_image(
        &state.db,
        state.image_storage,
        &id,
        &format!("customization/{filename}"),
        output.get_ref(),
    )
    .await?;
    Ok(Json(json!({"ok":true})))
}

async fn get_customization_media(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((id, name)): Path<(String, String)>,
) -> ApiResult<Response> {
    own_app(&state.db, &headers, &id).await?;
    let filename = customization_media_name(&name)?;
    let bytes = load_image(
        &state.db,
        state.image_storage,
        &id,
        &format!("customization/{filename}"),
    )
    .await?
    .ok_or_else(|| anyhow!("customization image not found"))?;
    Ok(([(header::CONTENT_TYPE, "image/png")], bytes).into_response())
}

async fn upload_firebase(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    mut multipart: Multipart,
) -> ApiResult<Json<Value>> {
    own_app(&state.db, &headers, &id).await?;
    let package: String = sqlx::query_scalar("SELECT package FROM apps WHERE id=?")
        .bind(&id)
        .fetch_one(&state.db)
        .await?;
    while let Some(field) = multipart.next_field().await? {
        if field.name() == Some("firebase") {
            let bytes = field.bytes().await?;
            let document: Value = serde_json::from_slice(&bytes)
                .context("Firebase configuration is not valid JSON")?;
            let clients = document
                .get("client")
                .and_then(Value::as_array)
                .ok_or_else(|| anyhow!("Firebase config must contain a client array"))?;
            let package_matches = clients.iter().any(|client| {
                client
                    .pointer("/client_info/android_client_info/package_name")
                    .and_then(Value::as_str)
                    == Some(&package)
            });
            if !package_matches {
                return Err(anyhow!(
                    "Firebase configuration does not include Android package {package}"
                )
                .into());
            }
            let directory = PathBuf::from("uploads").join(&id);
            tokio::fs::create_dir_all(&directory).await?;
            tokio::fs::write(directory.join("google-services.json"), &bytes).await?;
            let mut config: Value = sqlx::query_scalar("SELECT config_json FROM apps WHERE id=?")
                .bind(&id)
                .fetch_one(&state.db)
                .await?;
            config["notifications"] = json!({"configured":true});
            sqlx::query("UPDATE apps SET config_json=? WHERE id=?")
                .bind(config)
                .bind(id)
                .execute(&state.db)
                .await?;
            return Ok(Json(json!({"ok":true})));
        }
    }
    Err(anyhow!("multipart form must include a Firebase configuration file").into())
}

async fn save_icon(
    db: &MySqlPool,
    storage: ImageStorage,
    id: &str,
    source: &FsPath,
) -> anyhow::Result<()> {
    let image = image::open(source)
        .context("could not read icon image")?
        .resize_to_fill(1024, 1024, FilterType::Lanczos3);
    let mut output = Cursor::new(Vec::new());
    image.write_to(&mut output, ImageFormat::Png)?;
    store_image(db, storage, id, "icon.png", output.get_ref()).await?;
    sqlx::query("UPDATE apps SET icon_path=? WHERE id=?")
        .bind(image_reference(storage, id, "icon.png")?)
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

async fn build_history(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(app_id): Path<String>,
) -> ApiResult<Json<Value>> {
    own_app(&state.db, &headers, &app_id).await?;
    let rows = sqlx::query("SELECT id,status,CAST(created_at AS CHAR) AS created_at,apk_path,qr_path FROM builds WHERE app_id=? ORDER BY created_at DESC,id DESC")
        .bind(app_id)
        .fetch_all(&state.db)
        .await?;
    let builds = rows
        .into_iter()
        .map(|row| {
            Ok(BuildRecord {
                id: row.try_get("id")?,
                status: row.try_get("status")?,
                created_at: row.try_get("created_at")?,
                has_apk: row.try_get::<Option<String>, _>("apk_path")?.is_some(),
                has_qr: row.try_get::<Option<String>, _>("qr_path")?.is_some(),
            })
        })
        .collect::<Result<Vec<_>, sqlx::Error>>()?;
    Ok(Json(json!({"builds":builds})))
}

async fn delete_build(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(build_id): Path<String>,
) -> ApiResult<Json<Value>> {
    require_user(&state.db, &headers).await?;
    let row = sqlx::query("SELECT app_id,status,apk_path,aab_path,qr_path FROM builds WHERE id=?")
        .bind(&build_id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| anyhow!("build not found"))?;
    let app_id: String = row.try_get("app_id")?;
    own_app(&state.db, &headers, &app_id).await?;
    let status: String = row.try_get("status")?;
    if matches!(status.as_str(), "pending" | "building") {
        return Err(anyhow!("cannot delete a build while it is in progress").into());
    }
    let artifacts = [
        row.try_get::<Option<String>, _>("apk_path")?,
        row.try_get::<Option<String>, _>("aab_path")?,
        row.try_get::<Option<String>, _>("qr_path")?,
    ];
    let result = sqlx::query("DELETE FROM builds WHERE id=? AND status IN ('success','failed')")
        .bind(&build_id)
        .execute(&state.db)
        .await?;
    if result.rows_affected() != 1 {
        return Err(anyhow!("cannot delete a build while it is in progress").into());
    }
    for path in artifacts.iter().flatten() {
        remove_build_artifact(path).await?;
    }
    Ok(Json(json!({"ok":true})))
}

async fn remove_build_artifact(path: &str) -> anyhow::Result<()> {
    let mut components = FsPath::new(path).components();
    if !matches!(components.next(), Some(std::path::Component::Normal(root)) if root == "builds") {
        anyhow::bail!("build artifact path is outside the builds directory");
    }
    let Some(std::path::Component::Normal(filename)) = components.next() else {
        anyhow::bail!("build artifact path is invalid");
    };
    if components.next().is_some() {
        anyhow::bail!("build artifact path is invalid");
    }
    let build_dir = FsPath::new("builds");
    let root_metadata = match tokio::fs::symlink_metadata(build_dir).await {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    if !root_metadata.is_dir() {
        anyhow::bail!("build artifacts directory is not a directory");
    }
    let artifact = build_dir.join(filename);
    match tokio::fs::symlink_metadata(&artifact).await {
        Ok(metadata) if metadata.is_file() || metadata.file_type().is_symlink() => {
            tokio::fs::remove_file(artifact).await?;
        }
        Ok(_) => anyhow::bail!("build artifact is not a file"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

async fn start_build(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    own_app(&state.db, &headers, &id).await?;
    let build_id = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO builds (id,app_id,status) VALUES (?,?, 'pending')")
        .bind(&build_id)
        .bind(&id)
        .execute(&state.db)
        .await?;
    let build_state = state.clone();
    let build_id_clone = build_id.clone();
    tokio::spawn(async move {
        if let Err(error) = execute_build(&build_state, &id, &build_id_clone).await {
            emit(
                &build_state,
                &build_id_clone,
                &format!("Build failed: {error:#}"),
            );
            if let Err(update_error) =
                sqlx::query("UPDATE builds SET status='failed',error=? WHERE id=?")
                    .bind(format!("{error:#}"))
                    .bind(&build_id_clone)
                    .execute(&build_state.db)
                    .await
            {
                eprintln!(
                    "could not persist failed build {}: {update_error}",
                    build_id_clone
                );
                emit(
                    &build_state,
                    &build_id_clone,
                    "Could not save failure status to the database.",
                );
            }
        }
    });
    Ok(Json(json!({"build_id":build_id})))
}

async fn run_build(state: &AppState, app_id: &str) -> anyhow::Result<String> {
    let build_id = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO builds (id,app_id,status) VALUES (?,?, 'pending')")
        .bind(&build_id)
        .bind(app_id)
        .execute(&state.db)
        .await?;
    if let Err(error) = execute_build(state, app_id, &build_id).await {
        sqlx::query("UPDATE builds SET status='failed',error=? WHERE id=?")
            .bind(format!("{error:#}"))
            .bind(&build_id)
            .execute(&state.db)
            .await?;
        return Err(error);
    }
    Ok(build_id)
}

async fn execute_build(state: &AppState, app_id: &str, build_id: &str) -> anyhow::Result<()> {
    sqlx::query("UPDATE builds SET status='building' WHERE id=?")
        .bind(build_id)
        .execute(&state.db)
        .await?;
    emit(state, build_id, "Checking website ownership...");
    if !check_verification(state, app_id).await? {
        anyhow::bail!("Ownership verification lost");
    }
    let row = sqlx::query(
        "SELECT name,package,url,config_json,icon_path,github_token_enc FROM apps WHERE id=?",
    )
    .bind(app_id)
    .fetch_one(&state.db)
    .await?;
    let name: String = row.try_get("name")?;
    let package: String = row.try_get("package")?;
    let url: String = row.try_get("url")?;
    let config: Option<Value> = row.try_get("config_json")?;
    let icon_path: Option<String> = row.try_get("icon_path")?;
    let github_token_enc: Option<String> = row.try_get("github_token_enc")?;
    let icon_data = match icon_path
        .as_deref()
        .and_then(|path| path.strip_prefix("mysql:"))
    {
        Some(image_key) => load_image(&state.db, state.image_storage, app_id, image_key).await?,
        None => None,
    };
    let project = PathBuf::from("projects").join(&package);
    let config = config.unwrap_or_else(|| json!({}));
    emit(state, build_id, "Preparing offline site...");
    prepare_offline_site(
        state,
        app_id,
        build_id,
        &config,
        github_token_enc.as_deref(),
        &project,
    )
    .await?;
    emit(state, build_id, "Generating Android project...");
    render_android_project(&project, &name, &package, &url, config.clone()).await?;
    copy_customization_media(&state.db, state.image_storage, app_id, &config, &project).await?;
    generate_android_icons(
        icon_path
            .as_deref()
            .filter(|path| !path.starts_with("mysql:")),
        icon_data.as_deref(),
        &project,
    )
    .await?;
    let firebase_path = PathBuf::from("uploads")
        .join(app_id)
        .join("google-services.json");
    if tokio::fs::try_exists(&firebase_path).await? {
        tokio::fs::copy(firebase_path, project.join("app/google-services.json")).await?;
    }
    tokio::fs::create_dir_all("keystores").await?;
    tokio::fs::create_dir_all("builds").await?;
    let keystore = PathBuf::from("keystores").join(format!("{package}.jks"));
    if !keystore.exists() {
        emit(state, build_id, "Creating signing keystore...");
        run_command(
            state,
            build_id,
            "keytool",
            &[
                "-genkeypair",
                "-v",
                "-keystore",
                keystore.to_str().unwrap_or_default(),
                "-alias",
                "alex",
                "-storepass",
                "alex2026",
                "-keypass",
                "alex2026",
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
        )
        .await
        .context("keytool failed; install JDK 17 and put keytool on PATH")?;
    }
    emit(state, build_id, "Generating Gradle wrapper...");
    run_command(
        state,
        build_id,
        "gradle",
        &["wrapper", "--gradle-version", "8.9"],
        Some(&project),
    )
    .await
    .context(
        "Gradle wrapper generation failed; install Gradle and Android SDK platform/build-tools 34",
    )?;
    emit(state, build_id, "Running Gradle release build...");
    let wrapper = if cfg!(windows) {
        "gradlew.bat"
    } else {
        "./gradlew"
    };
    run_command(
        state,
        build_id,
        wrapper,
        &["--no-daemon", "assembleRelease"],
        Some(&project),
    )
    .await
    .context("Gradle build failed; install Gradle and Android SDK platform/build-tools 34")?;
    let generated = project.join("app/build/outputs/apk/release/app-release.apk");
    let apk = PathBuf::from("builds").join(format!("{build_id}.apk"));
    tokio::fs::copy(&generated, &apk)
        .await
        .context("Gradle did not produce the release APK")?;
    if let Ok(sdk) = env::var("ANDROID_HOME").or_else(|_| env::var("ANDROID_SDK_ROOT")) {
        let signer = PathBuf::from(sdk)
            .join("build-tools")
            .join("34.0.0")
            .join(if cfg!(windows) {
                "apksigner.bat"
            } else {
                "apksigner"
            });
        if signer.exists() {
            let signer_path = signer.to_string_lossy().to_string();
            run_command(
                state,
                build_id,
                &signer_path,
                &["verify", apk.to_str().unwrap_or_default()],
                None,
            )
            .await?;
        }
    }
    let public_url = env::var("ALEX_PUBLIC_URL").unwrap_or_else(|_| "http://127.0.0.1:8080".into());
    let qr = QrCode::new(format!(
        "{}/api/builds/{build_id}/download",
        public_url.trim_end_matches('/')
    ))?;
    let width = qr.width() as u32;
    let scale = 8;
    let quiet_zone = 4;
    let mut image = GrayImage::from_pixel(
        (width + quiet_zone * 2) * scale,
        (width + quiet_zone * 2) * scale,
        Luma([255]),
    );
    for y in 0..width {
        for x in 0..width {
            if qr[(x as usize, y as usize)] == Color::Dark {
                for dy in 0..scale {
                    for dx in 0..scale {
                        image.put_pixel(
                            (x + quiet_zone) * scale + dx,
                            (y + quiet_zone) * scale + dy,
                            Luma([0]),
                        );
                    }
                }
            }
        }
    }
    let qr_path = PathBuf::from("builds").join(format!("{build_id}-qr.png"));
    image.save(&qr_path)?;
    sqlx::query("UPDATE builds SET status='success',apk_path=?,qr_path=? WHERE id=?")
        .bind(apk.to_string_lossy().to_string())
        .bind(qr_path.to_string_lossy().to_string())
        .bind(build_id)
        .execute(&state.db)
        .await?;
    emit(state, build_id, "Build complete. APK is ready to download.");
    Ok(())
}

async fn run_command(
    state: &AppState,
    build_id: &str,
    program: &str,
    args: &[&str],
    cwd: Option<&FsPath>,
) -> anyhow::Result<()> {
    let mut command = if cfg!(windows) {
        let mut command = Command::new("cmd");
        command.arg("/C").arg(program).args(args);
        command
    } else {
        let mut command = Command::new(program);
        command.args(args);
        command
    };
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(dir) = cwd {
        command.current_dir(dir);
    }
    let mut child = command
        .spawn()
        .with_context(|| format!("could not start {program}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("missing command stdout"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| anyhow!("missing command stderr"))?;
    let state_out = state.clone();
    let id_out = build_id.to_owned();
    let out_task = tokio::spawn(async move {
        let mut lines = BufReader::new(stdout).lines();
        while let Some(line) = lines.next_line().await? {
            emit(&state_out, &id_out, &line);
        }
        Ok::<(), std::io::Error>(())
    });
    let state_err = state.clone();
    let id_err = build_id.to_owned();
    let err_task = tokio::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        while let Some(line) = lines.next_line().await? {
            emit(&state_err, &id_err, &line);
        }
        Ok::<(), std::io::Error>(())
    });
    let status = child.wait().await?;
    out_task.await??;
    err_task.await??;
    if !status.success() {
        anyhow::bail!("{program} exited with status {status}");
    }
    Ok(())
}

fn emit(state: &AppState, build_id: &str, text: &str) {
    let mut logs = state
        .build_logs
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if logs.len() >= 1024 && !logs.contains_key(build_id) {
        if let Some(oldest) = logs.keys().next().cloned() {
            logs.remove(&oldest);
        }
    }
    let log = logs.entry(build_id.to_owned()).or_default();
    if log.len() < 1000 {
        log.push(text.to_owned());
    }
    drop(logs);
    println!("  [{build_id}] {text}");
    let _ = state
        .build_events
        .send(json!({"build_id":build_id,"message":text}).to_string());
}

async fn build_events(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    let user_id = require_user(&state.db, &headers).await?;
    let owns_build: Option<String> = sqlx::query_scalar(
        "SELECT b.id FROM builds b JOIN apps a ON a.id=b.app_id WHERE b.id=? AND a.user_id=?",
    )
    .bind(&id)
    .bind(user_id)
    .fetch_optional(&state.db)
    .await?;
    owns_build.ok_or_else(|| anyhow!("build not found"))?;
    let receiver = state.build_events.subscribe();
    let replay = state
        .build_logs
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&id)
        .cloned()
        .unwrap_or_default();
    let replay_stream = futures_util::stream::iter(
        replay
            .into_iter()
            .map(|message| Ok(Event::default().data(message))),
    );
    let live_stream = BroadcastStream::new(receiver).filter_map(move |message| {
        let id = id.clone();
        async move {
            message.ok().and_then(|text| {
                let value: Value = serde_json::from_str(&text).ok()?;
                (value["build_id"] == id).then(|| {
                    Ok(Event::default().data(value["message"].as_str().unwrap_or("").to_string()))
                })
            })
        }
    });
    Ok(Sse::new(replay_stream.chain(live_stream)).keep_alive(KeepAlive::default()))
}

async fn download_build(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let row = sqlx::query("SELECT apk_path FROM builds WHERE id=? AND status='success'")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| anyhow!("APK not found"))?;
    let path: String = row.try_get("apk_path")?;
    let bytes = tokio::fs::read(path).await?;
    Ok((
        [
            (
                header::CONTENT_TYPE,
                "application/vnd.android.package-archive",
            ),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"app.apk\"",
            ),
        ],
        bytes,
    )
        .into_response())
}

async fn download_qr(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Response> {
    let row = sqlx::query("SELECT qr_path FROM builds WHERE id=? AND status='success'")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| anyhow!("QR code not found"))?;
    let path: String = row.try_get("qr_path")?;
    let bytes = tokio::fs::read(path).await?;
    Ok(([(header::CONTENT_TYPE, "image/png")], bytes).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::AnimationDecoder;
    use std::io::{Cursor, Write};

    #[test]
    fn embedded_tutorial_gifs_are_animated_and_decodable() {
        for name in [
            "hero-demo",
            "ownership",
            "onboarding",
            "splash",
            "notifications",
            "build",
        ] {
            let asset = SiteAssets::get(&format!("static/gifs/{name}.gif"))
                .expect("tutorial GIF should be embedded");
            let decoder = image::codecs::gif::GifDecoder::new(Cursor::new(asset.data))
                .expect("tutorial GIF should decode");
            let frames = decoder
                .into_frames()
                .collect_frames()
                .expect("tutorial GIF frames should decode");
            assert_eq!(frames.len(), 4, "{name} should loop through four frames");
        }
    }

    #[test]
    fn cli_logo_svg_is_embedded_with_matching_colors_and_depth() {
        let asset = SiteAssets::get("static/logo.svg").expect("A-LEX logo should be embedded");
        let svg = String::from_utf8_lossy(&asset.data);

        assert!(svg.contains("<title id=\"logo-title\">A-LEX</title>"));
        assert!(svg.contains("fill=\"#8b82ff\""));
        assert!(svg.contains("fill=\"#2f278b\""));
        assert!(svg.contains("transform=\"translate(10 10)\""));
        assert!(svg.contains("transform=\"translate(20 20)\""));
    }

    #[test]
    fn package_names_reject_invalid_segments() {
        assert!(valid_package("com.example.site"));
        assert!(!valid_package("com.4example.site"));
        assert!(!valid_package("com.example..site"));
        assert!(!valid_package("example"));
    }

    #[test]
    fn website_metadata_parser_collects_branding_and_resolves_links() {
        let url = reqwest::Url::parse("https://example.com/products").unwrap();
        let metadata = parse_site_metadata(
            r#"<html><head><title>Fallback title</title>
            <meta property="og:title" content="A &amp; B">
            <meta name="description" content="A useful &quot;description&quot;">
            <meta property="og:image" content="/social.png">
            <link rel="shortcut icon" href="/favicon-32.png"></head></html>"#,
            &url,
        );
        assert_eq!(metadata.title, "A & B");
        assert_eq!(metadata.description, "A useful \"description\"");
        assert_eq!(
            metadata.icon_urls.first().map(String::as_str),
            Some("/favicon-32.png")
        );
        assert_eq!(metadata.hero_url.as_deref(), Some("/social.png"));
    }

    #[test]
    fn metadata_fetch_rejects_non_public_addresses() {
        for address in ["127.0.0.1", "10.0.0.1", "169.254.169.254", "::1", "fc00::1"] {
            assert!(!is_public_ip(address.parse().unwrap()), "{address}");
        }
        assert!(is_public_ip("8.8.8.8".parse().unwrap()));
    }

    #[test]
    fn duplicate_email_errors_are_recognized_without_exposing_database_details() {
        assert!(is_duplicate_email_details(
            Some("1062"),
            "Duplicate entry 'user@example.com' for key 'users.email'"
        ));
        assert!(!is_duplicate_email_details(
            Some("1062"),
            "Duplicate entry 'id' for key 'users.PRIMARY'"
        ));
        assert!(!is_duplicate_email_details(
            Some("1048"),
            "email cannot be null"
        ));
    }

    #[test]
    fn customization_image_names_are_restricted_to_known_files() {
        assert_eq!(customization_media_name("splash").unwrap(), "splash.png");
        assert_eq!(customization_media_name("slide-4").unwrap(), "slide-4.png");
        assert!(customization_media_name("slide-5").is_err());
        assert!(customization_media_name("../secret").is_err());
    }

    #[tokio::test]
    async fn verification_file_download_uses_exact_token_and_safe_filename() {
        let filename = "alex-verify-0123456789abcdef0123456789abcdef.txt";
        let response = verification_file_response(filename, "exact-token").unwrap();

        assert_eq!(
            response.headers()[header::CONTENT_DISPOSITION]
                .to_str()
                .unwrap(),
            format!("attachment; filename=\"{filename}\"")
        );
        assert_eq!(
            response.headers()[header::CONTENT_TYPE].to_str().unwrap(),
            "text/plain; charset=utf-8"
        );
        assert_eq!(
            response.headers()[header::CACHE_CONTROL].to_str().unwrap(),
            "no-store"
        );
        assert_eq!(
            String::from_utf8(
                axum::body::to_bytes(response.into_body(), 1024)
                    .await
                    .unwrap()
                    .to_vec()
            )
            .unwrap(),
            "exact-token"
        );
        assert!(verification_file_response("../token.txt", "token").is_err());
        assert!(
            verification_file_response(
                "alex-verify-0123456789abcdef0123456789abcdef.txt\";evil",
                "token"
            )
            .is_err()
        );
    }

    #[test]
    fn cli_init_instructions_include_exact_root_verification_file() {
        let instructions = cli_verification_instructions(
            "app-id",
            "https://example.com/nested/page",
            "alex-verify-token.txt",
            "token",
        )
        .unwrap();

        assert!(instructions.contains("Created app app-id."));
        assert!(
            instructions.contains("Place this file at https://example.com/alex-verify-token.txt")
        );
        assert!(instructions.contains("Filename: alex-verify-token.txt"));
        assert!(instructions.contains("Exact file content: token"));
        assert!(instructions.contains("with no trailing newline."));
    }

    #[test]
    fn cli_logo_has_a_block_face_and_three_dimensional_extrusion() {
        let logo = alex_logo_grid();

        assert_eq!(logo.len(), 7);
        assert!(logo.iter().flatten().any(|pixel| *pixel == 1));
        assert!(logo.iter().flatten().any(|pixel| *pixel == 2));
        assert_eq!(logo[0][2], 2);
        assert_eq!(logo[0][14], 2);
        assert_eq!(logo[0][21], 2);
        assert_eq!(logo[0][28], 2);
    }

    #[test]
    fn offline_github_source_accepts_only_repository_urls() {
        assert_eq!(
            github_repository_parts("https://github.com/acme/site.git").unwrap(),
            ("acme".to_owned(), "site".to_owned())
        );
        assert!(github_repository_parts("http://github.com/acme/site").is_err());
        assert!(github_repository_parts("https://github.com.evil/acme/site").is_err());
        assert!(github_repository_parts("https://github.com/acme/site/tree/main").is_err());
        assert!(safe_relative_path("../outside").is_err());
    }

    #[test]
    fn private_repository_token_encryption_authenticates_ciphertext() {
        let master_key = [42; 32];
        let nonce = [7; 12];
        let encrypted = encrypt_token_with_key(&master_key, nonce, "ghp-example-token").unwrap();
        assert_eq!(
            decrypt_token_with_key(&master_key, &encrypted).unwrap(),
            "ghp-example-token"
        );
        let mut tampered = encrypted.into_bytes();
        let last = tampered.len() - 1;
        tampered[last] = if tampered[last] == b'0' { b'1' } else { b'0' };
        assert!(
            decrypt_token_with_key(&master_key, &String::from_utf8(tampered).unwrap()).is_err()
        );
    }

    #[test]
    fn offline_zip_extracts_site_folder_and_rejects_traversal() {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file(
            "repo/docs/index.html",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(b"<h1>Offline</h1>").unwrap();
        zip.start_file(
            "repo/docs/assets/site.css",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(b"body{}").unwrap();
        let archive = zip.finish().unwrap().into_inner();

        let destination = env::temp_dir().join(format!("alex-offline-test-{}", Uuid::new_v4()));
        extract_offline_archive(&archive, &destination, "docs", true).unwrap();
        assert_eq!(
            std::fs::read(destination.join("index.html")).unwrap(),
            b"<h1>Offline</h1>"
        );
        assert_eq!(
            std::fs::read(destination.join("assets/site.css")).unwrap(),
            b"body{}"
        );
        std::fs::remove_dir_all(destination).unwrap();

        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("../escape.html", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"unsafe").unwrap();
        let unsafe_archive = zip.finish().unwrap().into_inner();
        assert!(validate_offline_archive(&unsafe_archive).is_err());
    }

    #[tokio::test]
    async fn android_templates_render_escaped_app_data() {
        let project = env::temp_dir().join(format!("alex-template-test-{}", Uuid::new_v4()));
        let config = json!({
            "splash": {"type":"lottie", "duration":9000},
            "onboarding_settings":{
                "button_placement":"top",
                "button_alignment":"right",
                "button_style":"outline",
                "button_color_source":"custom",
                "button_color":"#336699",
                "button_text_color":"#FAFAFA",
                "button_radius":4,
                "button_label":"Next chapter",
                "finish_label":"Let's go",
                "show_skip":false,
                "background":"#F0EFFF",
                "primary_color":"#123456",
                "secondary_color":"#ABCDEF",
                "use_cards":false
            },
            "onboarding":[{
                "title":"A \"quoted\" slide",
                "description":"First line\nsecond line",
                "image":true,
                "layout":"mixed",
                "image_fit":"contain",
                "image_position":"bottom",
                "text_alignment":"left",
                "card_color":"#EEEFFF",
                "card_radius":18,
                "card_shadow":false
            }]
        });
        render_android_project(
            &project,
            "A \"LEX\"",
            "com.example.site",
            "https://example.com/",
            config,
        )
        .await
        .expect("Android templates should render");

        let splash = tokio::fs::read_to_string(
            project.join("app/src/main/java/com/example/site/SplashActivity.kt"),
        )
        .await
        .unwrap();
        let onboarding = tokio::fs::read_to_string(
            project.join("app/src/main/java/com/example/site/OnboardingActivity.kt"),
        )
        .await
        .unwrap();
        let manifest = tokio::fs::read_to_string(project.join("app/src/main/AndroidManifest.xml"))
            .await
            .unwrap();
        assert!(splash.contains("\"lottie\" -> setContentView"));
        assert!(onboarding.contains(r#""A \"quoted\" slide""#));
        assert!(onboarding.contains(r#""First line\nsecond line""#));
        assert!(onboarding.contains(r#""slide-0.png""#));
        assert!(onboarding.contains(r#""mixed""#));
        assert!(onboarding.contains(r#""contain""#));
        assert!(onboarding.contains(r#""bottom""#));
        assert!(onboarding.contains(r#""left""#));
        assert!(onboarding.contains("private val buttonX = 50"));
        assert!(onboarding.contains("private val buttonY = 14"));
        assert!(onboarding.contains("private val buttonWidth = 66"));
        assert!(onboarding.contains("private val buttonTextSize = 14"));
        assert!(onboarding.contains("private val buttonRadius = 4"));
        assert!(onboarding.contains("private val buttonStyle = \"outline\""));
        assert!(onboarding.contains("private val buttonColor = Color.parseColor(\"#336699\")"));
        assert!(onboarding.contains("private val buttonTextColor = Color.parseColor(\"#FAFAFA\")"));
        assert!(onboarding.contains("private val useCards = false"));
        assert!(onboarding.contains("private val primaryColor = Color.parseColor(\"#123456\")"));
        assert!(onboarding.contains("private val secondaryColor = Color.parseColor(\"#ABCDEF\")"));
        assert!(onboarding.contains("button.elevation = 0f"));
        assert!(onboarding.contains("if (useCards) GradientDrawable()"));
        assert!(onboarding.contains("private val buttonLabel = \"Next chapter\""));
        assert!(onboarding.contains("private val finishLabel = \"Let's go\""));
        assert!(onboarding.contains("private val showSkip = false"));
        assert!(onboarding.contains("Color.parseColor(\"#F0EFFF\")"));
        assert!(onboarding.contains("\"#EEEFFF\""));
        assert!(onboarding.contains("cornerRadius = dp(slide.cardRadius).toFloat()"));
        assert!(onboarding.contains("private fun applyButtonPosition()"));
        assert!(onboarding.contains("ImageView.ScaleType.FIT_CENTER"));
        assert!(onboarding.contains("\"bottom\" -> height - scaledHeight"));
        assert!(manifest.contains("usesCleartextTraffic=\"false\""));
        tokio::fs::remove_dir_all(project).await.unwrap();
    }

    #[tokio::test]
    async fn android_templates_use_fetched_branding_and_custom_layout_values() {
        let project = env::temp_dir().join(format!("alex-branding-test-{}", Uuid::new_v4()));
        let config = json!({
            "splash":{
                "type":"slideshow",
                "duration":2600,
                "image":true,
                "image_source":"site-logo",
                "show_site_icon":true,
                "show_text":true
            },
            "site_metadata":{
                "title":"Example Site",
                "description":"A polished website description."
            },
            "onboarding":[],
            "onboarding_settings":{
                "button_x":27,
                "button_y":64,
                "button_width":78,
                "button_text_size":18
            }
        });
        render_android_project(
            &project,
            "Example",
            "com.example.site",
            "https://example.com/",
            config,
        )
        .await
        .expect("site branding should render into Android templates");

        let splash = tokio::fs::read_to_string(
            project.join("app/src/main/java/com/example/site/SplashActivity.kt"),
        )
        .await
        .unwrap();
        let onboarding = tokio::fs::read_to_string(
            project.join("app/src/main/java/com/example/site/OnboardingActivity.kt"),
        )
        .await
        .unwrap();
        assert!(splash.contains("ImageView.ScaleType.FIT_CENTER"));
        assert!(splash.contains("assets.open(\"site-logo.png\")"));
        assert!(splash.contains("\"Example Site\""));
        assert!(onboarding.contains("private val buttonX = 27"));
        assert!(onboarding.contains("private val buttonY = 64"));
        assert!(onboarding.contains("private val buttonWidth = 78"));
        assert!(onboarding.contains("private val buttonTextSize = 18"));
        assert!(onboarding.contains("\"A polished website description.\""));
        tokio::fs::remove_dir_all(project).await.unwrap();
    }
}
