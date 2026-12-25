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

use storage::{ImageStorage, image_reference, load_image, store_image};

const MAX_OFFLINE_UNPACKED_BYTES: u64 = 100 * 1024 * 1024;

#[derive(RustEmbed)]
#[folder = "site/"]
struct SiteAssets;

#[derive(Parser)]
#[command(
    name = "alex",
    version,
    about = "Turn websites into signed Android apps"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<CommandLine>,
}

#[derive(Subcommand)]
enum CommandLine {
    Serve,
    Init {
        #[arg(long)]
        url: String,
        #[arg(long)]
        name: String,
        #[arg(long)]
        package: String,
    },
    Verify {
        #[arg(long)]
        app_id: String,
    },
    Build {
        #[arg(long)]
        app_id: String,
    },
    Icon {
        #[arg(long)]
        app_id: String,
        #[arg(long)]
        src: PathBuf,
    },
}

fn print_cli_banner() {
    let color = std::io::stdout().is_terminal() && env::var_os("NO_COLOR").is_none();
    println!();
    for row in alex_logo_grid() {
        for cell in row {
            match (cell, color) {
                (2, true) => print!("\x1b[38;2;139;130;255m██\x1b[0m"),
                (1, true) => print!("\x1b[38;2;47;39;139m░░\x1b[0m"),
                (2, false) => print!("##"),
                (1, false) => print!("::"),
                (_, _) => print!("  "),
            }
        }
        println!();
    }
    if color {
        println!("\x1b[1;38;2;91;77;255m  WEBSITE  ->  ANDROID  BUILDER\x1b[0m");
        println!("\x1b[38;2;119;119;139m  Save your build. Ship with confidence.\x1b[0m");
    } else {
        println!("  WEBSITE  ->  ANDROID  BUILDER");
        println!("  Save your build. Ship with confidence.");
    }
    println!();
}

fn alex_logo_grid() -> Vec<Vec<u8>> {
    const LETTERS: [[&str; 5]; 5] = [
        ["  #  ", " # # ", "#####", "#   #", "#   #"],
        ["     ", "     ", "#####", "     ", "     "],
        ["#    ", "#    ", "#    ", "#    ", "#####"],
        ["#####", "#    ", "#### ", "#    ", "#####"],
        ["#   #", " # # ", "  #  ", " # # ", "#   #"],
    ];
    let gap = 2;
    let width = LETTERS.len() * 5 + (LETTERS.len() - 1) * gap + 2;
    let mut grid = vec![vec![0; width]; 7];

    for (letter_index, letter) in LETTERS.iter().enumerate() {
        let offset = letter_index * (5 + gap);
        for (y, line) in letter.iter().enumerate() {
            for (x, pixel) in line.bytes().enumerate() {
                if pixel == b'#' {
                    for depth in 1..=2 {
                        grid[y + depth][offset + x + depth] = 1;
                    }
                }
            }
        }
    }

    for (letter_index, letter) in LETTERS.iter().enumerate() {
        let offset = letter_index * (5 + gap);
        for (y, line) in letter.iter().enumerate() {
            for (x, pixel) in line.bytes().enumerate() {
                if pixel == b'#' {
                    grid[y][offset + x] = 2;
                }
            }
        }
    }
    grid
}

fn cli_verification_instructions(
    app_id: &str,
    app_url: &str,
    filename: &str,
    token: &str,
) -> anyhow::Result<String> {
    let verify_url = reqwest::Url::parse(app_url)?.join(&format!("/{filename}"))?;
    Ok(format!(
        "Created app {app_id}.\n\
         Place this file at {verify_url}\n\
         Filename: {filename}\n\
         Exact file content: {token}\n\
         The file must contain only the token, with no trailing newline."
    ))
}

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

struct SiteMetadata {
    title: String,
    description: String,
    icon_urls: Vec<String>,
    hero_url: Option<String>,
}

fn is_public_ip(address: IpAddr) -> bool {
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

async fn metadata_client(url: &reqwest::Url) -> anyhow::Result<Client> {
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

async fn get_site_response(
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

fn parse_html_attributes(tag: &str) -> HashMap<String, String> {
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

fn html_tags(html: &str, tag_name: &str) -> Vec<HashMap<String, String>> {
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

fn decode_html_entities(value: &str) -> String {
    value
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn clean_html_text(value: &str) -> String {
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

fn parse_site_metadata(html: &str, page_url: &reqwest::Url) -> SiteMetadata {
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

async fn bounded_response_bytes(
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

async fn download_site_image(candidate: &str, page_url: &reqwest::Url) -> anyhow::Result<Vec<u8>> {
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

async fn save_site_image(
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

async fn sync_site_defaults(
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

async fn refresh_site_defaults(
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

async fn use_site_icon(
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

async fn upload_offline_site(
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

fn validate_offline_archive(bytes: &[u8]) -> anyhow::Result<()> {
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

fn github_repository_parts(repository: &str) -> anyhow::Result<(String, String)> {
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

fn validate_offline_config(config: &Value) -> anyhow::Result<()> {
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

fn safe_relative_path(value: &str) -> anyhow::Result<PathBuf> {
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

fn github_encryption_key() -> anyhow::Result<[u8; 32]> {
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

fn encrypt_github_token(token: &str) -> anyhow::Result<String> {
    let key = github_encryption_key()?;
    let nonce_bytes: [u8; 12] = Uuid::new_v4().as_bytes()[..12]
        .try_into()
        .expect("UUID nonce has twelve bytes");
    encrypt_token_with_key(&key, nonce_bytes, token)
}

fn encrypt_token_with_key(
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

fn decrypt_github_token(ciphertext: &str) -> anyhow::Result<String> {
    decrypt_token_with_key(&github_encryption_key()?, ciphertext)
}

fn decrypt_token_with_key(key_bytes: &[u8; 32], ciphertext: &str) -> anyhow::Result<String> {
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

fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(DIGITS[(byte >> 4) as usize] as char);
        encoded.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    encoded
}

fn hex_decode(encoded: &str) -> anyhow::Result<Vec<u8>> {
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

async fn fetch_github_archive(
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

fn extract_offline_archive(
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

async fn prepare_offline_site(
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

fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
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

async fn generate_android_icons(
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

async fn render_android_project(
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

async fn copy_customization_media(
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

async fn copy_stored_image(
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

async fn cli_user(db: &MySqlPool) -> anyhow::Result<String> {
    let email = env::var("ALEX_CLI_EMAIL").unwrap_or_else(|_| "alex-cli@localhost".into());
    if let Some(id) = sqlx::query_scalar("SELECT id FROM users WHERE email=?")
        .bind(&email)
        .fetch_optional(db)
        .await?
    {
        return Ok(id);
    }
    let id = Uuid::new_v4().to_string();
    let password = Uuid::new_v4().to_string();
    let hash = bcrypt::hash(password, bcrypt::DEFAULT_COST)?;
    sqlx::query("INSERT INTO users (id,email,password_hash) VALUES (?,?,?)")
        .bind(&id)
        .bind(email)
        .bind(hash)
        .execute(db)
        .await?;
    Ok(id)
}
