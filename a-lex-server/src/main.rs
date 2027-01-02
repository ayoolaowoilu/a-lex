use anyhow::{Context, anyhow};
use axum::{
    Json, Router,
    body::Body,
    extract::{DefaultBodyLimit, Multipart, Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use axum_extra::extract::cookie::Cookie;
use futures_util::{StreamExt, TryStreamExt};
use image::{ImageFormat, imageops::FilterType};
use reqwest::Client;
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
#[cfg(test)]
use rust_embed::RustEmbed;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{MySqlPool, Row, mysql::MySqlPoolOptions};
use std::{
    env,
    io::{Cursor, Write},
    net::{IpAddr, SocketAddr},
    path::{Path as FsPath, PathBuf},
    time::Duration,
};
use uuid::Uuid;
use zip::{ZipArchive, write::SimpleFileOptions};

#[path = "../../src/offline.rs"]
mod offline;
#[path = "../../src/offline_utils.rs"]
mod offline_utils;
#[cfg(test)]
#[path = "../../src/project_generation.rs"]
mod project_generation;
#[path = "../../src/site_metadata.rs"]
mod site_metadata;
#[path = "../../src/storage.rs"]
mod storage;

use storage::{ImageStorage, image_reference, load_image, store_image};

use offline::*;
use offline_utils::*;
#[cfg(test)]
use project_generation::*;
use site_metadata::*;

#[cfg(test)]
#[derive(RustEmbed)]
#[folder = "../site/"]
struct SiteAssets;

#[derive(Clone)]
struct AppState {
    db: MySqlPool,
    image_storage: ImageStorage,
    http: Client,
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
        let settings_path = self
            .0
            .downcast_ref::<SettingsValidationError>()
            .map(|error| error.path.as_str());
        let (status, message) = if self.0.downcast_ref::<sqlx::Error>().is_some() {
            eprintln!("request failed: {:#}", self.0);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal server error".to_owned(),
            )
        } else if settings_path.is_some() {
            (StatusCode::BAD_REQUEST, detail)
        } else if detail == "authentication required"
            || detail == "session expired; please log in again"
            || detail == "invalid email or password"
        {
            (StatusCode::UNAUTHORIZED, detail)
        } else if detail == "email already registered; log in instead" {
            (StatusCode::CONFLICT, detail)
        } else if detail.ends_with("not found") {
            (StatusCode::NOT_FOUND, detail)
        } else {
            (StatusCode::BAD_REQUEST, detail)
        };
        let body = match settings_path {
            Some(path) => json!({"error":message,"category":"settings","path":path}),
            None => json!({"error":message}),
        };
        (status, Json(body)).into_response()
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
}

#[derive(Serialize)]
struct BuildInputManifest {
    name: String,
    package: String,
    url: String,
    config_json: Value,
    github_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    site_defaults_warning: Option<String>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();
    let state = make_state().await?;
    serve(state).await
}

async fn make_state() -> anyhow::Result<AppState> {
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
    Ok(AppState {
        db,
        image_storage,
        http,
    })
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
        .route("/api/health", get(health))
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
        .route("/api/apps/{id}/build-inputs", get(download_build_inputs))
        .fallback(api_not_found)
        .layer(DefaultBodyLimit::max(52 * 1024 * 1024))
        .layer(tower_http::trace::TraceLayer::new_for_http())
        .with_state(state);
    let address: SocketAddr = env::var("ALEX_LISTEN")
        .unwrap_or_else(|_| "127.0.0.1:8080".into())
        .parse()?;
    let listener = tokio::net::TcpListener::bind(address).await?;
    println!("A-LEX shared API: http://{address}");
    axum::serve(listener, app).await?;
    Ok(())
}

async fn health() -> impl IntoResponse {
    Json(json!({"status":"ok"}))
}

async fn api_not_found() -> impl IntoResponse {
    (StatusCode::NOT_FOUND, Json(json!({"error":"not found"})))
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
            return Err(SettingsValidationError::new(
                "/offline/github_token",
                "GitHub token must be 1–512 characters",
            )
            .into());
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
    let row = sqlx::query("SELECT a.id,a.name,a.package,a.url,a.verified,a.verify_token,a.verify_file,a.icon_path,a.config_json,a.github_token_enc,CAST(a.created_at AS CHAR) AS created_at FROM apps a WHERE a.id=?")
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

const MAX_BUILD_INPUT_BYTES: usize = 100 * 1024 * 1024;

fn build_inputs_require_https(public_url: &str, secure_cookie: bool) -> bool {
    reqwest::Url::parse(public_url).ok().is_some_and(|url| {
        url.scheme() == "https"
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none()
    }) && secure_cookie
}

fn build_inputs_request_is_https(
    public_url: &str,
    secure_cookie: bool,
    headers: &HeaderMap,
) -> bool {
    if !build_inputs_require_https(public_url, secure_cookie)
        || !headers
            .get("x-forwarded-proto")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.eq_ignore_ascii_case("https"))
    {
        return false;
    }
    let Ok(public_url) = reqwest::Url::parse(public_url) else {
        return false;
    };
    let Some(host) = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    let Ok(request_url) = reqwest::Url::parse(&format!("https://{host}/")) else {
        return false;
    };
    request_url
        .host_str()
        .zip(public_url.host_str())
        .is_some_and(|(request_host, public_host)| {
            request_host.eq_ignore_ascii_case(public_host)
                && request_url.port_or_known_default() == public_url.port_or_known_default()
        })
}

async fn download_build_inputs(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let public_url = env::var("ALEX_PUBLIC_URL")
        .context("configure ALEX_PUBLIC_URL with the public HTTPS origin")?;
    if !build_inputs_request_is_https(
        &public_url,
        env::var("ALEX_COOKIE_SECURE").as_deref() == Ok("true"),
        &headers,
    ) {
        return Err(anyhow!(
            "build inputs contain private credentials and require an HTTPS request, matching public host, and secure cookies"
        )
        .into());
    }
    own_app(&state.db, &headers, &id).await?;
    if !check_verification(&state, &id).await? {
        return Err(anyhow!("verify website ownership before building locally").into());
    }
    let website_url: String = sqlx::query_scalar("SELECT url FROM apps WHERE id=?")
        .bind(&id)
        .fetch_one(&state.db)
        .await?;
    let site_defaults_warning = match sync_site_defaults(&state, &id, &website_url).await {
        Ok(warning) => warning,
        Err(error) => {
            let message = format!("{error:#}");
            eprintln!("could not fetch website defaults for app {id} before build: {message}");
            Some(format!(
                "Website defaults could not be refreshed before the build: {message}"
            ))
        }
    };
    let row = sqlx::query(
        "SELECT name,package,url,config_json,icon_path,github_token_enc FROM apps WHERE id=?",
    )
    .bind(&id)
    .fetch_one(&state.db)
    .await?;
    let config: Value = row
        .try_get::<Option<Value>, _>("config_json")?
        .unwrap_or_else(|| json!({}));
    validate_offline_config(&config)?;
    let offline_source = config
        .pointer("/offline/source")
        .and_then(Value::as_str)
        .unwrap_or("fallback")
        .to_owned();
    let github_token = if offline_source == "github" {
        row.try_get::<Option<String>, _>("github_token_enc")?
            .as_deref()
            .map(decrypt_github_token)
            .transpose()?
    } else {
        None
    };
    let manifest = BuildInputManifest {
        name: row.try_get("name")?,
        package: row.try_get("package")?,
        url: row.try_get("url")?,
        config_json: config,
        github_token,
        site_defaults_warning,
    };

    let mut files = Vec::new();
    let icon_path: Option<String> = row.try_get("icon_path")?;
    if let Some(icon_path) = icon_path {
        let key = icon_path.strip_prefix("mysql:").unwrap_or_else(|| {
            if icon_path.ends_with("site-logo.png") {
                "customization/site-logo.png"
            } else {
                "icon.png"
            }
        });
        if let Some(bytes) = load_image(&state.db, state.image_storage, &id, key).await? {
            files.push(("icon.png".to_owned(), bytes));
        }
    }
    for key in [
        "customization/splash.png",
        "customization/site-logo.png",
        "customization/site-hero.png",
        "customization/onboarding-background.png",
        "customization/slide-0.png",
        "customization/slide-1.png",
        "customization/slide-2.png",
        "customization/slide-3.png",
        "customization/slide-4.png",
    ] {
        if let Some(bytes) = load_image(&state.db, state.image_storage, &id, key).await? {
            files.push((key.to_owned(), bytes));
        }
    }
    if offline_source == "upload" {
        let path = FsPath::new("uploads").join(&id).join("offline-site.zip");
        files.push((
            "offline-site.zip".to_owned(),
            tokio::fs::read(path)
                .await
                .context("uploaded offline site ZIP is missing")?,
        ));
    }
    let firebase_path = FsPath::new("uploads")
        .join(&id)
        .join("google-services.json");
    if tokio::fs::try_exists(&firebase_path).await? {
        files.push((
            "google-services.json".to_owned(),
            tokio::fs::read(firebase_path).await?,
        ));
    }
    let archive = create_build_inputs_archive(&manifest, files)?;
    let mut response = Body::from(archive).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/zip"),
    );
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store, private"),
    );
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!(
            "attachment; filename=\"alex-build-inputs-{id}.zip\""
        ))?,
    );
    Ok(response)
}

fn create_build_inputs_archive(
    manifest: &BuildInputManifest,
    files: Vec<(String, Vec<u8>)>,
) -> anyhow::Result<Vec<u8>> {
    let cursor = Cursor::new(Vec::new());
    let mut archive = zip::ZipWriter::new(cursor);
    let options = SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .unix_permissions(0o600);
    let manifest = serde_json::to_vec(manifest)?;
    let mut total = manifest.len();
    archive.start_file("build-input.json", options)?;
    archive.write_all(&manifest)?;
    for (name, bytes) in files {
        total = total.saturating_add(bytes.len());
        if total > MAX_BUILD_INPUT_BYTES {
            anyhow::bail!("build inputs exceed the 100 MB transfer limit");
        }
        archive.start_file(name, options)?;
        archive.write_all(&bytes)?;
    }
    let bytes = archive.finish()?.into_inner();
    if bytes.len() > MAX_BUILD_INPUT_BYTES {
        anyhow::bail!("compressed build inputs exceed the 100 MB transfer limit");
    }
    Ok(bytes)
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
        "onboarding-background" => Ok("onboarding-background.png".to_owned()),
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
            let document: Value = serde_json::from_slice(&bytes).map_err(|_| {
                SettingsValidationError::new(
                    "/notifications/firebase",
                    "Firebase configuration is not valid JSON",
                )
            })?;
            let clients = document
                .get("client")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    SettingsValidationError::new(
                        "/notifications/firebase",
                        "Firebase config must contain a client array",
                    )
                })?;
            let package_matches = clients.iter().any(|client| {
                client
                    .pointer("/client_info/android_client_info/package_name")
                    .and_then(Value::as_str)
                    == Some(&package)
            });
            if !package_matches {
                return Err(SettingsValidationError::new(
                    "/notifications/firebase",
                    format!("Firebase configuration does not include Android package {package}"),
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
    Err(SettingsValidationError::new(
        "/notifications/firebase",
        "multipart form must include a Firebase configuration file",
    )
    .into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[tokio::test]
    async fn health_endpoint_does_not_require_database_state() {
        let response = health().await.into_response();
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn settings_validation_response_identifies_the_invalid_field() {
        let validation_error =
            validate_offline_config(&json!({"offline":{"source":"unknown"}})).unwrap_err();
        let response = ApiError(anyhow::Error::new(validation_error)).into_response();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["category"], "settings");
        assert_eq!(body["path"], "/offline/source");
        assert_eq!(body["error"], "offline source must be fallback, github, or upload");
    }

    #[test]
    fn build_input_downloads_require_https_and_secure_cookies() {
        assert!(build_inputs_require_https("https://alex.example.com", true));
        assert!(!build_inputs_require_https("http://alex.example.com", true));
        assert!(!build_inputs_require_https(
            "https://alex.example.com/path",
            true
        ));
        assert!(!build_inputs_require_https(
            "https://alex.example.com",
            false
        ));

        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("alex.example.com"));
        headers.insert("x-forwarded-proto", HeaderValue::from_static("https"));
        assert!(build_inputs_request_is_https(
            "https://alex.example.com",
            true,
            &headers
        ));
        assert!(!build_inputs_request_is_https(
            "https://alex.example.com",
            true,
            &HeaderMap::new()
        ));
        headers.insert(header::HOST, HeaderValue::from_static("other.example.com"));
        assert!(!build_inputs_request_is_https(
            "https://alex.example.com",
            true,
            &headers
        ));
    }

    #[test]
    fn build_input_archive_contains_only_local_build_materials() {
        let manifest = BuildInputManifest {
            name: "Local app".to_owned(),
            package: "com.example.local".to_owned(),
            url: "https://example.com".to_owned(),
            config_json: json!({"offline":{"source":"fallback"}}),
            github_token: Some("private-token".to_owned()),
            site_defaults_warning: Some("Website defaults could not be refreshed.".to_owned()),
        };
        let archive = create_build_inputs_archive(
            &manifest,
            vec![("icon.png".to_owned(), b"icon bytes".to_vec())],
        )
        .unwrap();
        let mut zip = ZipArchive::new(Cursor::new(archive)).unwrap();
        let mut manifest_json = String::new();
        zip.by_name("build-input.json")
            .unwrap()
            .read_to_string(&mut manifest_json)
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&manifest_json).unwrap()["site_defaults_warning"],
            "Website defaults could not be refreshed."
        );
        assert!(zip.by_name("icon.png").is_ok());
        assert!(zip.by_name("local.apk").is_err());
    }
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
        assert_eq!(
            customization_media_name("onboarding-background").unwrap(),
            "onboarding-background.png"
        );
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
        let build_gradle = tokio::fs::read_to_string(project.join("app/build.gradle.kts"))
            .await
            .unwrap();
        assert!(build_gradle.contains("compileSdk = 35"));
        assert!(build_gradle.contains("targetSdk = 34"));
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
        let gradle = tokio::fs::read_to_string(project.join("app/build.gradle.kts"))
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
        assert!(gradle.contains("sourceCompatibility = JavaVersion.VERSION_17"));
        assert!(gradle.contains("targetCompatibility = JavaVersion.VERSION_17"));
        assert!(gradle.contains("jvmTarget = \"17\""));
        tokio::fs::remove_dir_all(project).await.unwrap();
    }
}
