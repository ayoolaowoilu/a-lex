use anyhow::{anyhow, Context};
use axum::{
    body::Body,
    extract::{DefaultBodyLimit, Multipart, Path, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{sse::{Event, KeepAlive}, IntoResponse, Response, Sse},
    routing::{get, post},
    Json, Router,
};
use clap::{Parser, Subcommand};
use futures_util::Stream;
use image::{imageops::FilterType, ImageFormat};
use minijinja::Environment;
use qrcode::{render::svg, QrCode};
use reqwest::Client;
use rust_embed::RustEmbed;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{mysql::MySqlPoolOptions, MySqlPool, Row};
use std::{convert::Infallible, env, net::SocketAddr, path::{Path as FsPath, PathBuf}, process::Stdio, time::Duration};
use tokio::{io::{AsyncBufReadExt, BufReader}, process::Command, sync::broadcast};
use tokio_stream::wrappers::BroadcastStream;
use uuid::Uuid;

#[derive(RustEmbed)]
#[folder = "site/"]
struct SiteAssets;

#[derive(Parser)]
#[command(name = "alex", version, about = "Turn websites into signed Android apps")]
struct Cli {
    #[command(subcommand)]
    command: Option<CommandLine>,
}

#[derive(Subcommand)]
enum CommandLine {
    Serve,
    Init { #[arg(long)] url: String, #[arg(long)] name: String, #[arg(long)] package: String },
    Verify { #[arg(long)] app_id: String },
    Build { #[arg(long)] app_id: String },
    Icon { #[arg(long)] app_id: String, #[arg(long)] src: PathBuf },
}

#[derive(Clone)]
struct AppState {
    db: MySqlPool,
    http: Client,
    build_events: broadcast::Sender<String>,
}

#[derive(Debug)]
struct ApiError(anyhow::Error);

impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(error: E) -> Self { Self(error.into()) }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        eprintln!("request failed: {:#}", self.0);
        (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": self.0.to_string()}))).into_response()
    }
}

type ApiResult<T> = Result<T, ApiError>;

#[derive(Deserialize)]
struct Credentials { email: String, password: String }

#[derive(Deserialize)]
struct NewApp { name: String, package: String, url: String }

#[derive(Deserialize)]
struct AppUpdate { name: Option<String>, package: Option<String>, url: Option<String>, config_json: Option<Value> }

#[derive(Serialize)]
struct AppRecord {
    id: String, name: String, package: String, url: String, verified: bool,
    verify_token: Option<String>, verify_file: Option<String>, icon_path: Option<String>,
    config_json: Option<Value>, created_at: String, last_build_status: Option<String>,
    apk_path: Option<String>, qr_path: Option<String>,
}

#[derive(Deserialize)]
struct EventQuery { user: Option<String> }

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();
    let cli = Cli::parse();
    let (state, _) = make_state().await?;
    match cli.command.unwrap_or(CommandLine::Serve) {
        CommandLine::Serve => serve(state).await,
        CommandLine::Init { url, name, package } => {
            let user_id = cli_user(&state.db).await?;
            let id = create_app(&state.db, &user_id, NewApp { name, package, url }).await?;
            println!("Created app {id}. Add its ownership file before building.");
            Ok(())
        }
        CommandLine::Verify { app_id } => {
            let ok = check_verification(&state, &app_id).await?;
            println!("{}", if ok { "Ownership verified." } else { "Ownership verification failed." });
            if !ok { std::process::exit(1); }
            Ok(())
        }
        CommandLine::Build { app_id } => {
            let build_id = run_build(&state, &app_id).await?;
            println!("Build {build_id} completed.");
            Ok(())
        }
        CommandLine::Icon { app_id, src } => {
            save_icon(&state.db, &app_id, &src).await?;
            println!("Icon saved.");
            Ok(())
        }
    }
}

async fn make_state() -> anyhow::Result<(AppState, broadcast::Receiver<String>)> {
    let url = env::var("DATABASE_URL").unwrap_or_else(|_| "mysql://user:pass@localhost/alex".to_owned());
    let db = MySqlPoolOptions::new().max_connections(10).connect(&url).await
        .with_context(|| format!("could not connect to MySQL at {url}; configure DATABASE_URL in .env"))?;
    migrate(&db).await?;
    let http = Client::builder().timeout(Duration::from_secs(12)).user_agent("A-LEX/0.1 ownership-check").build()?;
    let (build_events, receiver) = broadcast::channel(256);
    Ok((AppState { db, http, build_events }, receiver))
}

async fn migrate(db: &MySqlPool) -> anyhow::Result<()> {
    for sql in [
        "CREATE TABLE IF NOT EXISTS users (id CHAR(36) PRIMARY KEY, email VARCHAR(255) UNIQUE NOT NULL, password_hash VARCHAR(255) NOT NULL, created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP)",
        "CREATE TABLE IF NOT EXISTS apps (id CHAR(36) PRIMARY KEY, user_id CHAR(36) NOT NULL, name VARCHAR(100) NOT NULL, package VARCHAR(255) NOT NULL, url VARCHAR(500) NOT NULL, verified TINYINT(1) DEFAULT 0, verify_token VARCHAR(255), verify_file VARCHAR(255), icon_path VARCHAR(500), config_json JSON, created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP, FOREIGN KEY (user_id) REFERENCES users(id))",
        "CREATE TABLE IF NOT EXISTS builds (id CHAR(36) PRIMARY KEY, app_id CHAR(36) NOT NULL, apk_path VARCHAR(500), aab_path VARCHAR(500), qr_path VARCHAR(500), status ENUM('pending','building','success','failed') DEFAULT 'pending', error TEXT, created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP, FOREIGN KEY (app_id) REFERENCES apps(id))",
        "CREATE TABLE IF NOT EXISTS sessions (token CHAR(36) PRIMARY KEY, user_id CHAR(36) NOT NULL, expires_at TIMESTAMP NOT NULL, FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE)",
    ] { sqlx::query(sql).execute(db).await?; }
    Ok(())
}

async fn serve(state: AppState) -> anyhow::Result<()> {
    let app = Router::new()
        .route("/api/register", post(register))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/me", get(me))
        .route("/api/apps", get(list_apps).post(new_app))
        .route("/api/apps/{id}", get(get_app).patch(update_app).delete(delete_app))
        .route("/api/apps/{id}/verify", post(verify_app))
        .route("/api/apps/{id}/icon", post(upload_icon))
        .route("/api/apps/{id}/build", post(start_build))
        .route("/api/builds/{id}/events", get(build_events))
        .route("/api/builds/{id}/download", get(download_build))
        .route("/static/{*path}", get(static_asset))
        .fallback(get(page))
        .layer(DefaultBodyLimit::max(12 * 1024 * 1024))
        .layer(tower_http::trace::TraceLayer::new_for_http())
        .with_state(state);
    let address: SocketAddr = env::var("ALEX_LISTEN").unwrap_or_else(|_| "127.0.0.1:8080".into()).parse()?;
    let listener = tokio::net::TcpListener::bind(address).await?;
    println!("A-LEX dashboard: http://{address}");
    axum::serve(listener, app).await?;
    Ok(())
}

async fn page(uri: axum::http::Uri) -> Response {
    let requested = uri.path().trim_start_matches('/');
    let filename = if requested.is_empty() { "index.html" } else if requested.ends_with('/') { "index.html" } else { requested };
    match SiteAssets::get(filename) {
        Some(file) => embedded_response(filename, file.data.into_owned()),
        None => match SiteAssets::get("index.html") {
            Some(file) => embedded_response("index.html", file.data.into_owned()),
            None => StatusCode::NOT_FOUND.into_response(),
        }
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
    let mime = match FsPath::new(path).extension().and_then(|s| s.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8", "css" => "text/css; charset=utf-8", "js" => "text/javascript; charset=utf-8",
        "svg" => "image/svg+xml", "gif" => "image/gif", "png" => "image/png", "json" => "application/json", _ => "application/octet-stream"
    };
    ([(header::CONTENT_TYPE, HeaderValue::from_static(mime))], Body::from(data)).into_response()
}

async fn register(State(state): State<AppState>, Json(body): Json<Credentials>) -> ApiResult<Response> {
    validate_credentials(&body)?;
    let hash = bcrypt::hash(body.password, bcrypt::DEFAULT_COST)?;
    let id = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO users (id,email,password_hash) VALUES (?,?,?)").bind(&id).bind(body.email.to_lowercase()).bind(hash).execute(&state.db).await?;
    create_session_response(&state.db, &id).await
}

async fn login(State(state): State<AppState>, Json(body): Json<Credentials>) -> ApiResult<Response> {
    let row = sqlx::query("SELECT id,password_hash FROM users WHERE email=?").bind(body.email.to_lowercase()).fetch_optional(&state.db).await?
        .ok_or_else(|| anyhow!("invalid email or password"))?;
    let id: String = row.try_get("id")?;
    let hash: String = row.try_get("password_hash")?;
    if !bcrypt::verify(body.password, &hash)? { return Err(anyhow!("invalid email or password").into()); }
    create_session_response(&state.db, &id).await
}

async fn logout(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Response> {
    if let Some(token) = session_token(&headers) { sqlx::query("DELETE FROM sessions WHERE token=?").bind(token).execute(&state.db).await?; }
    let mut response = Json(json!({"ok":true})).into_response();
    response.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_static("alex_session=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0"));
    Ok(response)
}

async fn me(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let id = require_user(&state.db, &headers).await?;
    let email: String = sqlx::query_scalar("SELECT email FROM users WHERE id=?").bind(id).fetch_one(&state.db).await?;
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
    let cookie = format!("alex_session={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age=2592000");
    response.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_str(&cookie)?);
    Ok(response)
}

fn session_token(headers: &HeaderMap) -> Option<String> {
    headers.get(header::COOKIE)?.to_str().ok()?.split(';').find_map(|part| {
        let (key, value) = part.trim().split_once('=')?;
        (key == "alex_session").then(|| value.to_owned())
    })
}

async fn require_user(db: &MySqlPool, headers: &HeaderMap) -> anyhow::Result<String> {
    let token = session_token(headers).ok_or_else(|| anyhow!("authentication required"))?;
    sqlx::query_scalar("SELECT user_id FROM sessions WHERE token=? AND expires_at>NOW()").bind(token).fetch_optional(db).await?
        .ok_or_else(|| anyhow!("session expired; please log in again"))
}

async fn list_apps(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let user_id = require_user(&state.db, &headers).await?;
    let rows = sqlx::query("SELECT id FROM apps WHERE user_id=? ORDER BY created_at DESC").bind(user_id).fetch_all(&state.db).await?;
    let mut apps = Vec::new();
    for row in rows {
        let id: String = row.try_get("id")?;
        let _ = check_verification(&state, &id).await;
        if let Some(app) = load_app(&state.db, &id).await? { apps.push(serde_json::to_value(app)?); }
    }
    Ok(Json(json!({"apps":apps})))
}

async fn new_app(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<NewApp>) -> ApiResult<Json<Value>> {
    let user_id = require_user(&state.db, &headers).await?;
    let id = create_app(&state.db, &user_id, body).await?;
    Ok(Json(json!({"id":id})))
}

async fn create_app(db: &MySqlPool, user_id: &str, body: NewApp) -> anyhow::Result<String> {
    if body.name.trim().is_empty() || body.name.len() > 100 { anyhow::bail!("app name must be 1–100 characters"); }
    if !valid_package(&body.package) { anyhow::bail!("package must be a valid reverse-domain identifier, such as com.example.site"); }
    let parsed = reqwest::Url::parse(&body.url).context("URL must be absolute")?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() { anyhow::bail!("URL must use http or https"); }
    let id = Uuid::new_v4().to_string();
    let token = Uuid::new_v4().simple().to_string();
    let file = format!("alex-verify-{token}.txt");
    sqlx::query("INSERT INTO apps (id,user_id,name,package,url,verify_token,verify_file,config_json) VALUES (?,?,?,?,?,?,?,?)")
        .bind(&id).bind(user_id).bind(body.name.trim()).bind(body.package).bind(parsed.to_string()).bind(token)
        .bind(file).bind(json!({"splash":{"type":"static","duration":1800},"onboarding":[],"notifications":false}))
        .execute(db).await?;
    Ok(id)
}

async fn get_app(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    own_app(&state.db, &headers, &id).await?;
    let app = load_app(&state.db, &id).await?.ok_or_else(|| anyhow!("app not found"))?;
    Ok(Json(serde_json::to_value(app)?))
}

async fn update_app(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<String>, Json(body): Json<AppUpdate>) -> ApiResult<Json<Value>> {
    own_app(&state.db, &headers, &id).await?;
    if let Some(name) = body.name { if name.trim().is_empty() || name.len() > 100 { anyhow::bail!("app name must be 1–100 characters"); } sqlx::query("UPDATE apps SET name=? WHERE id=?").bind(name.trim()).bind(&id).execute(&state.db).await?; }
    if let Some(package) = body.package { if !valid_package(&package) { anyhow::bail!("invalid package identifier"); } sqlx::query("UPDATE apps SET package=? WHERE id=?").bind(package).bind(&id).execute(&state.db).await?; }
    if let Some(url) = body.url { let parsed = reqwest::Url::parse(&url)?; if !matches!(parsed.scheme(), "http"|"https") { anyhow::bail!("URL must use http or https"); } sqlx::query("UPDATE apps SET url=? WHERE id=?").bind(parsed.to_string()).bind(&id).execute(&state.db).await?; }
    if let Some(config) = body.config_json { sqlx::query("UPDATE apps SET config_json=? WHERE id=?").bind(config).bind(&id).execute(&state.db).await?; }
    Ok(Json(json!({"ok":true})))
}

async fn delete_app(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    own_app(&state.db, &headers, &id).await?;
    sqlx::query("DELETE FROM builds WHERE app_id=?").bind(&id).execute(&state.db).await?;
    sqlx::query("DELETE FROM apps WHERE id=?").bind(id).execute(&state.db).await?;
    Ok(Json(json!({"ok":true})))
}

async fn own_app(db: &MySqlPool, headers: &HeaderMap, id: &str) -> anyhow::Result<String> {
    let user = require_user(db, headers).await?;
    let found: Option<String> = sqlx::query_scalar("SELECT id FROM apps WHERE id=? AND user_id=?").bind(id).bind(&user).fetch_optional(db).await?;
    found.ok_or_else(|| anyhow!("app not found"))
}

fn valid_package(package: &str) -> bool {
    package.len() <= 255 && package.split('.').count() >= 2 && package.split('.').all(|part| !part.is_empty() && part.chars().enumerate().all(|(i,c)| c.is_ascii_alphanumeric() || (c=='_' && i>0)) && part.chars().next().unwrap_or('0').is_ascii_alphabetic())
}

async fn load_app(db: &MySqlPool, id: &str) -> anyhow::Result<Option<AppRecord>> {
    let row = sqlx::query("SELECT a.id,a.name,a.package,a.url,a.verified,a.verify_token,a.verify_file,a.icon_path,a.config_json,CAST(a.created_at AS CHAR) AS created_at,b.status AS last_build_status,b.apk_path,b.qr_path FROM apps a LEFT JOIN builds b ON b.app_id=a.id AND b.created_at=(SELECT MAX(b2.created_at) FROM builds b2 WHERE b2.app_id=a.id) WHERE a.id=?")
        .bind(id).fetch_optional(db).await?;
    row.map(|r| Ok(AppRecord {
        id: r.try_get("id")?, name: r.try_get("name")?, package: r.try_get("package")?, url: r.try_get("url")?,
        verified: r.try_get::<i8,_>("verified")? != 0, verify_token: r.try_get("verify_token")?, verify_file: r.try_get("verify_file")?,
        icon_path: r.try_get("icon_path")?, config_json: r.try_get("config_json")?, created_at: r.try_get("created_at")?,
        last_build_status: r.try_get("last_build_status")?, apk_path: r.try_get("apk_path")?, qr_path: r.try_get("qr_path")?,
    })).transpose()
}

async fn verify_app(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    own_app(&state.db, &headers, &id).await?;
    let verified = check_verification(&state, &id).await?;
    Ok(Json(json!({"verified":verified})))
}

async fn check_verification(state: &AppState, id: &str) -> anyhow::Result<bool> {
    let row = sqlx::query("SELECT url,verify_token,verify_file FROM apps WHERE id=?").bind(id).fetch_optional(&state.db).await?
        .ok_or_else(|| anyhow!("app not found"))?;
    let url: String = row.try_get("url")?;
    let token: String = row.try_get("verify_token")?;
    let file: String = row.try_get("verify_file")?;
    let base = reqwest::Url::parse(&url)?;
    let target = base.join(&file)?;
    let verified = match state.http.get(target).send().await {
        Ok(response) if response.status().is_success() => response.text().await.map(|text| text.trim() == token).unwrap_or(false),
        _ => false,
    };
    sqlx::query("UPDATE apps SET verified=? WHERE id=?").bind(verified).bind(id).execute(&state.db).await?;
    Ok(verified)
}

async fn upload_icon(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<String>, mut multipart: Multipart) -> ApiResult<Json<Value>> {
    own_app(&state.db, &headers, &id).await?;
    while let Some(field) = multipart.next_field().await? {
        if field.name() == Some("icon") {
            let data = field.bytes().await?;
            let image = image::load_from_memory(&data).context("uploaded icon is not a supported image")?;
            let directory = PathBuf::from("uploads").join(&id);
            tokio::fs::create_dir_all(&directory).await?;
            let path = directory.join("icon.png");
            let image = image.resize_to_fill(1024, 1024, FilterType::Lanczos3);
            image.save_with_format(&path, ImageFormat::Png)?;
            let path_string = path.to_string_lossy().to_string();
            sqlx::query("UPDATE apps SET icon_path=? WHERE id=?").bind(path_string).bind(id).execute(&state.db).await?;
            return Ok(Json(json!({"ok":true})));
        }
    }
    anyhow::bail!("multipart form must include an icon file")
}

async fn save_icon(db: &MySqlPool, id: &str, source: &FsPath) -> anyhow::Result<()> {
    let image = image::open(source).context("could not read icon image")?.resize_to_fill(1024, 1024, FilterType::Lanczos3);
    let directory = PathBuf::from("uploads").join(id);
    tokio::fs::create_dir_all(&directory).await?;
    let output = directory.join("icon.png");
    image.save_with_format(&output, ImageFormat::Png)?;
    sqlx::query("UPDATE apps SET icon_path=? WHERE id=?").bind(output.to_string_lossy().to_string()).bind(id).execute(db).await?;
    Ok(())
}

async fn start_build(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    own_app(&state.db, &headers, &id).await?;
    let build_id = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO builds (id,app_id,status) VALUES (?,?, 'pending')").bind(&build_id).bind(&id).execute(&state.db).await?;
    let build_state = state.clone();
    let build_id_clone = build_id.clone();
    tokio::spawn(async move {
        if let Err(error) = execute_build(&build_state, &id, &build_id_clone).await {
            emit(&build_state, &build_id_clone, &format!("Build failed: {error:#}"));
            let _ = sqlx::query("UPDATE builds SET status='failed',error=? WHERE id=?").bind(format!("{error:#}")).bind(&build_id_clone).execute(&build_state.db).await;
        }
    });
    Ok(Json(json!({"build_id":build_id})))
}

async fn run_build(state: &AppState, app_id: &str) -> anyhow::Result<String> {
    let build_id = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO builds (id,app_id,status) VALUES (?,?, 'pending')").bind(&build_id).bind(app_id).execute(&state.db).await?;
    execute_build(state, app_id, &build_id).await?;
    Ok(build_id)
}

async fn execute_build(state: &AppState, app_id: &str, build_id: &str) -> anyhow::Result<()> {
    sqlx::query("UPDATE builds SET status='building' WHERE id=?").bind(build_id).execute(&state.db).await?;
    emit(state, build_id, "Checking website ownership...");
    if !check_verification(state, app_id).await? { anyhow::bail!("Ownership verification lost"); }
    let row = sqlx::query("SELECT name,package,url,config_json,icon_path FROM apps WHERE id=?").bind(app_id).fetch_one(&state.db).await?;
    let name: String = row.try_get("name")?;
    let package: String = row.try_get("package")?;
    let url: String = row.try_get("url")?;
    let config: Option<Value> = row.try_get("config_json")?;
    let icon_path: Option<String> = row.try_get("icon_path")?;
    emit(state, build_id, "Generating Android project...");
    let project = PathBuf::from("projects").join(&package);
    render_android_project(&project, &name, &package, &url, config.unwrap_or_else(|| json!({}))).await?;
    if let Some(icon) = icon_path {
        let _ = generate_android_icons(&icon, &project).await;
    }
    tokio::fs::create_dir_all("keystores").await?;
    tokio::fs::create_dir_all("builds").await?;
    let keystore = PathBuf::from("keystores").join(format!("{package}.jks"));
    if !keystore.exists() {
        emit(state, build_id, "Creating signing keystore...");
        run_command(state, build_id, "keytool", &["-genkeypair","-v","-keystore",keystore.to_str().unwrap_or_default(),"-alias","alex","-storepass","alex2026","-keypass","alex2026","-keyalg","RSA","-keysize","2048","-validity","10950","-dname","CN=A-LEX,OU=Apps,O=A-LEX,L=Unknown,ST=Unknown,C=US"], None).await
            .context("keytool failed; install JDK 17 and put keytool on PATH")?;
    }
    emit(state, build_id, "Running Gradle release build...");
    run_command(state, build_id, "gradle", &["--no-daemon","assembleRelease"], Some(&project)).await
        .context("Gradle build failed; install Gradle and Android SDK platform/build-tools 34")?;
    let generated = project.join("app/build/outputs/apk/release/app-release.apk");
    let apk = PathBuf::from("builds").join(format!("{build_id}.apk"));
    tokio::fs::copy(&generated, &apk).await.context("Gradle did not produce the release APK")?;
    if let Ok(sdk) = env::var("ANDROID_HOME").or_else(|_| env::var("ANDROID_SDK_ROOT")) {
        let signer = PathBuf::from(sdk).join("build-tools").join("34.0.0").join(if cfg!(windows) { "apksigner.bat" } else { "apksigner" });
        if signer.exists() {
            let signer_path = signer.to_string_lossy().to_string();
            run_command(state, build_id, &signer_path, &["verify", apk.to_str().unwrap_or_default()], None).await?;
        }
    }
    let qr = QrCode::new(format!("/api/builds/{build_id}/download"))?;
    let svg = qr.render::<svg::Color>().build();
    let qr_path = PathBuf::from("builds").join(format!("{build_id}-qr.svg"));
    tokio::fs::write(&qr_path, svg).await?;
    sqlx::query("UPDATE builds SET status='success',apk_path=?,qr_path=? WHERE id=?")
        .bind(apk.to_string_lossy().to_string()).bind(qr_path.to_string_lossy().to_string()).bind(build_id).execute(&state.db).await?;
    emit(state, build_id, "Build complete. APK is ready to download.");
    Ok(())
}

async fn run_command(state: &AppState, build_id: &str, program: &str, args: &[&str], cwd: Option<&FsPath>) -> anyhow::Result<()> {
    let mut command = Command::new(program);
    command.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(dir) = cwd { command.current_dir(dir); }
    let mut child = command.spawn().with_context(|| format!("could not start {program}"))?;
    let stdout = child.stdout.take().ok_or_else(|| anyhow!("missing command stdout"))?;
    let stderr = child.stderr.take().ok_or_else(|| anyhow!("missing command stderr"))?;
    let state_out = state.clone();
    let id_out = build_id.to_owned();
    let out_task = tokio::spawn(async move {
        let mut lines = BufReader::new(stdout).lines();
        while let Ok(Some(line)) = lines.next_line().await { emit(&state_out, &id_out, &line); }
    });
    let state_err = state.clone();
    let id_err = build_id.to_owned();
    let err_task = tokio::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await { emit(&state_err, &id_err, &line); }
    });
    let status = child.wait().await?;
    out_task.await?;
    err_task.await?;
    if !status.success() { anyhow::bail!("{program} exited with status {status}"); }
    Ok(())
}

fn emit(state: &AppState, build_id: &str, text: &str) {
    let _ = state.build_events.send(json!({"build_id":build_id,"message":text}).to_string());
}

async fn build_events(State(state): State<AppState>, Path(id): Path<String>) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let stream = BroadcastStream::new(state.build_events.subscribe()).filter_map(move |message| {
        let id = id.clone();
        async move {
            message.ok().and_then(|text| {
                let value: Value = serde_json::from_str(&text).ok()?;
                (value["build_id"] == id).then(|| Ok(Event::default().data(value["message"].as_str().unwrap_or("").to_string())))
            })
        }
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

async fn download_build(State(state): State<AppState>, Path(id): Path<String>, headers: HeaderMap) -> ApiResult<Response> {
    let user_id = require_user(&state.db, &headers).await?;
    let row = sqlx::query("SELECT b.apk_path FROM builds b JOIN apps a ON a.id=b.app_id WHERE b.id=? AND a.user_id=? AND b.status='success'")
        .bind(id).bind(user_id).fetch_optional(&state.db).await?.ok_or_else(|| anyhow!("APK not found"))?;
    let path: String = row.try_get("apk_path")?;
    let bytes = tokio::fs::read(path).await?;
    Ok(([(header::CONTENT_TYPE,"application/vnd.android.package-archive"),(header::CONTENT_DISPOSITION,"attachment; filename=\"app.apk\"")], bytes).into_response())
}

async fn generate_android_icons(source: &str, project: &FsPath) -> anyhow::Result<()> {
    let image = image::open(source)?.resize_to_fill(512, 512, FilterType::Lanczos3);
    let base = project.join("app/src/main/res");
    for (density, size) in [("mdpi",48),("hdpi",72),("xhdpi",96),("xxhdpi",144),("xxxhdpi",192)] {
        let dir = base.join(format!("mipmap-{density}"));
        tokio::fs::create_dir_all(&dir).await?;
        image.resize_exact(size,size,FilterType::Lanczos3).save(dir.join("ic_launcher.png"))?;
    }
    let play = project.join("app/src/main/play-icon.png");
    image.save(play)?;
    Ok(())
}

async fn render_android_project(project: &FsPath, name: &str, package: &str, url: &str, config: Value) -> anyhow::Result<()> {
    let mut env = Environment::new();
    env.add_template("settings.gradle.kts", include_str!("../templates/settings.gradle.kts.j2"))?;
    env.add_template("build.gradle.kts", include_str!("../templates/build.gradle.kts.j2"))?;
    env.add_template("manifest.xml", include_str!("../templates/AndroidManifest.xml.j2"))?;
    env.add_template("MainActivity.kt", include_str!("../templates/MainActivity.kt.j2"))?;
    env.add_template("SplashActivity.kt", include_str!("../templates/SplashActivity.kt.j2"))?;
    env.add_template("OnboardingActivity.kt", include_str!("../templates/OnboardingActivity.kt.j2"))?;
    env.add_template("AlexMessagingService.kt", include_str!("../templates/AlexMessagingService.kt.j2"))?;
    env.add_template("gradle.properties", include_str!("../templates/gradle.properties.j2"))?;
    env.add_template("strings.xml", include_str!("../templates/strings.xml.j2"))?;
    env.add_template("styles.xml", include_str!("../templates/styles.xml.j2"))?;
    let context = json!({"app_name":name,"package":package,"url":url,"config":config});
    let package_dir = format!("app/src/main/java/{}", package.replace('.', "/"));
    let strings_path = "app/src/main/res/values/strings.xml".to_owned();
    let styles_path = "app/src/main/res/values/styles.xml".to_owned();
    let splash_path = format!("{package_dir}/SplashActivity.kt");
    let onboarding_path = format!("{package_dir}/OnboardingActivity.kt");
    let messaging_path = format!("{package_dir}/AlexMessagingService.kt");
    for (template, output) in [
        ("settings.gradle.kts","settings.gradle.kts"),
        ("build.gradle.kts","app/build.gradle.kts"),
        ("manifest.xml","app/src/main/AndroidManifest.xml"),
        ("MainActivity.kt",&format!("{package_dir}/MainActivity.kt")),
        ("SplashActivity.kt",&splash_path),
        ("OnboardingActivity.kt",&onboarding_path),
        ("AlexMessagingService.kt",&messaging_path),
        ("gradle.properties","gradle.properties"),
        ("strings.xml",&strings_path),
        ("styles.xml",&styles_path),
    ] {
        let rendered = env.get_template(template)?.render(&context)?;
        let path = project.join(output);
        if let Some(parent) = path.parent() { tokio::fs::create_dir_all(parent).await?; }
        tokio::fs::write(path, rendered).await?;
    }
    Ok(())
}

async fn cli_user(db: &MySqlPool) -> anyhow::Result<String> {
    let email = env::var("ALEX_CLI_EMAIL").unwrap_or_else(|_| "alex-cli@localhost".into());
    if let Some(id) = sqlx::query_scalar("SELECT id FROM users WHERE email=?").bind(&email).fetch_optional(db).await? { return Ok(id); }
    let id = Uuid::new_v4().to_string();
    let password = Uuid::new_v4().to_string();
    let hash = bcrypt::hash(password, bcrypt::DEFAULT_COST)?;
    sqlx::query("INSERT INTO users (id,email,password_hash) VALUES (?,?,?)").bind(&id).bind(email).bind(hash).execute(db).await?;
    Ok(id)
}
