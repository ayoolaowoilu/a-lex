use super::*;
use crate::offline_utils::SettingsValidationError;
use reqwest::{
    Method, Response,
    header::{CONTENT_DISPOSITION, COOKIE, SET_COOKIE},
    multipart::{Form, Part},
};
use std::{error::Error, fmt};

#[derive(Debug)]
struct RemoteSettingsError {
    path: String,
    message: String,
}

impl fmt::Display for RemoteSettingsError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} (settings field: {})",
            self.message, self.path
        )
    }
}

impl Error for RemoteSettingsError {}

struct RemoteCli {
    base_url: reqwest::Url,
    http: Client,
    cookie: Option<String>,
}

impl RemoteCli {
    fn new(base_url: reqwest::Url, cookie: Option<String>) -> anyhow::Result<Self> {
        let http = Client::builder()
            .user_agent("A-LEX CLI")
            .build()
            .context("could not initialize the A-LEX API client")?;
        Ok(Self {
            base_url,
            http,
            cookie,
        })
    }

    fn endpoint(&self, path: &str) -> anyhow::Result<reqwest::Url> {
        let mut url = self.base_url.join("api/")?;
        url.path_segments_mut()
            .map_err(|_| anyhow!("the configured API origin cannot be used as an API base URL"))?
            .pop_if_empty()
            .extend(path.split('/'));
        Ok(url)
    }

    fn request(&self, method: Method, path: &str) -> anyhow::Result<reqwest::RequestBuilder> {
        let mut request = self.http.request(method, self.endpoint(path)?);
        if let Some(cookie) = &self.cookie {
            request = request.header(COOKIE, cookie);
        }
        Ok(request)
    }

    async fn login(&self, email: &str, password: &str) -> anyhow::Result<String> {
        let response = self
            .http
            .post(self.endpoint("login")?)
            .json(&json!({"email":email,"password":password}))
            .send()
            .await
            .context("could not connect to the A-LEX website")?;
        let response = ensure_success(response).await?;
        session_cookie(&response)
    }

    async fn register(&self, email: &str, password: &str) -> anyhow::Result<()> {
        let response = self
            .http
            .post(self.endpoint("register")?)
            .json(&json!({"email":email,"password":password}))
            .send()
            .await
            .context("could not connect to the A-LEX website")?;
        ensure_success(response).await?;
        Ok(())
    }

    async fn logout(&self) -> anyhow::Result<()> {
        let response = self
            .request(Method::POST, "logout")?
            .send()
            .await
            .context("could not sign out from the A-LEX website")?;
        ensure_success(response).await?;
        Ok(())
    }

    async fn list_apps(&self) -> anyhow::Result<()> {
        let response = self
            .request(Method::GET, "apps")?
            .send()
            .await
            .context("could not retrieve your apps")?;
        let value: Value = ensure_success(response)
            .await?
            .json()
            .await
            .context("A-LEX returned an invalid app list")?;
        let apps = value
            .get("apps")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow!("A-LEX response did not contain an app list"))?;
        if apps.is_empty() {
            terminal::info("No apps found. Create one with `alex init`.");
            return Ok(());
        }
        for app in apps {
            terminal::info(format!(
                "{}  {}  [{}]  {}",
                value_string(app, "id"),
                value_string(app, "name"),
                if app["verified"].as_bool().unwrap_or(false) {
                    "verified"
                } else {
                    "not verified"
                },
                value_string(app, "url")
            ));
        }
        Ok(())
    }

    async fn create_app(&self, url: &str, name: &str, package: &str) -> anyhow::Result<()> {
        let response = self
            .request(Method::POST, "apps")?
            .json(&json!({"url":url,"name":name,"package":package}))
            .send()
            .await
            .context("could not create app")?;
        let created: Value = ensure_success(response)
            .await?
            .json()
            .await
            .context("A-LEX returned an invalid app response")?;
        let app_id = created
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("A-LEX did not return the new app ID"))?;
        validate_id(app_id)?;

        let verification = self
            .request(Method::GET, &format!("apps/{app_id}/verification-file"))?
            .send()
            .await
            .context("app was created, but its verification file could not be downloaded")?;
        let verification = ensure_success(verification).await?;
        let filename = attachment_filename(&verification)?;
        let bytes = verification.bytes().await?;
        let output = env::current_dir()?.join(&filename);
        if tokio::fs::try_exists(&output).await? {
            anyhow::bail!(
                "verification file {} already exists; move it before retrying",
                output.display()
            );
        }
        tokio::fs::write(&output, bytes).await?;
        terminal::info(format!("Created app {app_id}."));
        terminal::info(format!("Verification file saved to {}.", output.display()));
        terminal::info(format!(
            "Upload that file unchanged to the root of {url}, then run `alex verify --app-id {app_id}`."
        ));
        if let Some(warning) = created.get("metadata_warning").and_then(Value::as_str) {
            terminal::warning(format!("Website defaults warning: {warning}"));
        }
        Ok(())
    }

    async fn verify_app(&self, app_id: &str) -> anyhow::Result<()> {
        validate_id(app_id)?;
        let response = self
            .request(Method::POST, &format!("apps/{app_id}/verify"))?
            .send()
            .await
            .context("could not verify website ownership")?;
        let value: Value = ensure_success(response)
            .await?
            .json()
            .await
            .context("A-LEX returned an invalid verification response")?;
        if value.get("verified").and_then(Value::as_bool) != Some(true) {
            anyhow::bail!(
                "website ownership was not verified; check that the verification file is publicly available at the exact URL"
            );
        }
        terminal::info(format!("Website ownership verified for {app_id}."));
        Ok(())
    }

    async fn configure(&self, app_id: &str, file: &FsPath) -> anyhow::Result<()> {
        validate_id(app_id)?;
        let config: Value =
            serde_json::from_slice(&tokio::fs::read(file).await.with_context(|| {
                format!("could not read configuration file {}", file.display())
            })?)
            .context("configuration file must contain valid JSON")?;
        if !config.is_object() {
            anyhow::bail!("configuration JSON must be an object");
        }
        let current = self
            .request(Method::GET, &format!("apps/{app_id}"))?
            .send()
            .await
            .context("could not read the current app configuration")?;
        let current: Value = ensure_success(current)
            .await?
            .json()
            .await
            .context("A-LEX returned an invalid app configuration")?;
        let mut merged = current
            .get("config_json")
            .filter(|value| value.is_object())
            .cloned()
            .unwrap_or_else(|| json!({}));
        merge_config(&mut merged, config);
        let response = self
            .request(Method::PATCH, &format!("apps/{app_id}"))?
            .json(&json!({"config_json":merged}))
            .send()
            .await
            .context("could not update app configuration")?;
        if let Err(error) = ensure_success(response).await {
            return open_settings_error(app_id, error).await;
        }
        terminal::info(format!("Updated configuration for {app_id}."));
        Ok(())
    }

    async fn upload_file(&self, path: &str, field: &str, file_path: &FsPath) -> anyhow::Result<()> {
        let file_name = file_path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| anyhow!("file path must have a valid file name"))?;
        let bytes = tokio::fs::read(file_path)
            .await
            .with_context(|| format!("could not read {}", file_path.display()))?;
        if bytes.is_empty() {
            anyhow::bail!("{} is empty", file_path.display());
        }
        let part = Part::bytes(bytes).file_name(file_name.to_owned());
        let form = Form::new().part(field.to_owned(), part);
        let response = self
            .request(Method::POST, path)?
            .multipart(form)
            .send()
            .await
            .with_context(|| format!("could not upload {}", file_path.display()))?;
        ensure_success(response).await?;
        Ok(())
    }

    async fn build(
        &self,
        app_id: &str,
        output: Option<PathBuf>,
        platform: BuildPlatform,
        project_only: bool,
        emulator: bool,
    ) -> anyhow::Result<()> {
        validate_id(app_id)?;
        terminal::info("Downloading app configuration and assets over HTTPS...");
        let response = self
            .request(Method::GET, &format!("apps/{app_id}/build-inputs"))?
            .send()
            .await
            .context("could not retrieve local build inputs")?;
        let mut response = match ensure_success(response).await {
            Ok(response) => response,
            Err(error) => return open_settings_error(app_id, error).await,
        };
        let mut archive = Vec::new();
        let mut progress = terminal::DownloadProgress::new(response.content_length());
        while let Some(chunk) = response.chunk().await? {
            if archive.len().saturating_add(chunk.len()) > 100 * 1024 * 1024 {
                anyhow::bail!("build inputs exceed the 100 MB transfer limit");
            }
            progress.update(chunk.len());
            archive.extend_from_slice(&chunk);
        }
        progress.finish();
        match local_build::build(app_id, archive, output, platform, project_only, emulator).await {
            Ok(()) => Ok(()),
            Err(error) => open_settings_error(app_id, error).await,
        }
    }
}

pub(super) fn api_origin() -> anyhow::Result<reqwest::Url> {
    parse_server_url(&cli_config::compiled_server_url()?)
}

pub(super) async fn execute(command: CommandLine) -> anyhow::Result<()> {
    match command {
        CommandLine::Register => return register_account().await,
        CommandLine::Login => return login_interactively().await,
        CommandLine::Logout => return logout().await,
        CommandLine::Docs => return crate::local_web::open_docs().await,
        _ => {}
    }

    let client = authenticated_client()?;
    match command {
        CommandLine::Register | CommandLine::Login | CommandLine::Logout => {
            unreachable!("authentication commands returned above")
        }
        CommandLine::Docs => unreachable!("the documentation command returned above"),
        CommandLine::Apps => client.list_apps().await,
        CommandLine::Init { url, name, package } => client.create_app(&url, &name, &package).await,
        CommandLine::Verify { app_id } => client.verify_app(&app_id).await,
        CommandLine::Build {
            app_id,
            output,
            platform,
            project_only,
            emulator,
        } => {
            client
                .build(&app_id, output, platform, project_only, emulator)
                .await
        }
        CommandLine::Icon { app_id, src } => {
            validate_id(&app_id)?;
            client
                .upload_file(&format!("apps/{app_id}/icon"), "icon", &src)
                .await?;
            terminal::info(format!("Icon uploaded for {app_id}."));
            Ok(())
        }
        CommandLine::Configure { app_id, file } => client.configure(&app_id, &file).await,
        CommandLine::UploadMedia { app_id, name, src } => {
            validate_id(&app_id)?;
            validate_id(&name)?;
            client
                .upload_file(&format!("apps/{app_id}/media/{name}"), "image", &src)
                .await?;
            terminal::info(format!("Uploaded {name} for {app_id}."));
            Ok(())
        }
        CommandLine::UploadOfflineSite { app_id, src } => {
            validate_id(&app_id)?;
            client
                .upload_file(&format!("apps/{app_id}/offline-site"), "site", &src)
                .await?;
            terminal::info(format!("Offline site uploaded for {app_id}."));
            Ok(())
        }
        CommandLine::UploadFirebase { app_id, src } => {
            validate_id(&app_id)?;
            match client
                .upload_file(&format!("apps/{app_id}/firebase"), "firebase", &src)
                .await
            {
                Ok(()) => {
                    terminal::info(format!("Firebase configuration uploaded for {app_id}."));
                    Ok(())
                }
                Err(error) => open_settings_error(&app_id, error).await,
            }
        }
    }
}

fn authenticated_client() -> anyhow::Result<RemoteCli> {
    let base_url = parse_server_url(&cli_config::compiled_server_url()?)?;
    let session = cli_config::load_session()?;
    if session.server_url != base_url.as_str() {
        anyhow::bail!(
            "this CLI uses a different server than your saved session; run `alex logout`, then `alex login`"
        );
    }
    RemoteCli::new(base_url, Some(session.cookie))
}

async fn login_interactively() -> anyhow::Result<()> {
    let base_url = parse_server_url(&cli_config::compiled_server_url()?)?;
    let email = cli_config::prompt_email()?;
    let password = cli_config::prompt_password("Password: ")?;
    let client = RemoteCli::new(base_url.clone(), None)?;
    let cookie = client.login(&email, &password).await?;
    cli_config::save_session(&cli_config::SavedSession {
        server_url: base_url.to_string(),
        cookie,
    })?;
    terminal::info(format!("Signed in as {email}."));
    terminal::info("Your password was not saved. Run `alex logout` to clear this session.");
    Ok(())
}

async fn register_account() -> anyhow::Result<()> {
    let base_url = parse_server_url(&cli_config::compiled_server_url()?)?;
    let email = cli_config::prompt_email()?;
    let password = cli_config::prompt_password("Password: ")?;
    let confirmation = cli_config::prompt_password("Confirm password: ")?;
    if password != confirmation {
        anyhow::bail!("passwords do not match");
    }
    let client = RemoteCli::new(base_url.clone(), None)?;
    client.register(&email, &password).await?;
    let cookie = client.login(&email, &password).await?;
    cli_config::save_session(&cli_config::SavedSession {
        server_url: base_url.to_string(),
        cookie,
    })?;
    terminal::info(format!("Account created and signed in as {email}."));
    Ok(())
}

async fn logout() -> anyhow::Result<()> {
    let Some(session) = cli_config::load_session_optional()? else {
        terminal::info("No saved A-LEX login.");
        return Ok(());
    };
    let base_url = parse_server_url(&cli_config::compiled_server_url()?)?;
    if session.server_url == base_url.as_str() {
        let client = RemoteCli::new(base_url, Some(session.cookie))?;
        client.logout().await?;
    } else {
        terminal::info(
            "The saved session belongs to another server; it will only be cleared locally.",
        );
    }
    cli_config::clear_session()?;
    terminal::info("Signed out.");
    Ok(())
}

fn parse_server_url(value: &str) -> anyhow::Result<reqwest::Url> {
    let mut url =
        reqwest::Url::parse(value).context("the server URL embedded in this CLI is invalid")?;
    let local_http =
        url.scheme() == "http" && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "::1"));
    if (url.scheme() != "https" && !local_http)
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        anyhow::bail!("the embedded server URL must be an HTTPS origin");
    }
    url.set_path("/");
    Ok(url)
}

fn session_cookie(response: &Response) -> anyhow::Result<String> {
    let cookie = response
        .headers()
        .get(SET_COOKIE)
        .and_then(|header| header.to_str().ok())
        .and_then(|header| header.split(';').next())
        .filter(|cookie| {
            cookie.starts_with("alex_session=") && cookie.len() > "alex_session=".len()
        })
        .ok_or_else(|| anyhow!("A-LEX login response did not include a session cookie"))?;
    Ok(cookie.to_owned())
}

async fn ensure_success(response: Response) -> anyhow::Result<Response> {
    if response.status().is_success() {
        return Ok(response);
    }
    let status = response.status();
    let url = response.url().to_string();
    let body = response
        .text()
        .await
        .context("could not read A-LEX API error response")?;
    if let Some(error) = remote_settings_error(status, &url, &body) {
        return Err(error);
    }
    anyhow::bail!("{}", response_error(status, &url, &body))
}

fn remote_settings_error(
    status: reqwest::StatusCode,
    url: &str,
    body: &str,
) -> Option<anyhow::Error> {
    let response: Value = serde_json::from_str(body).ok()?;
    if response.get("category").and_then(Value::as_str) != Some("settings") {
        return None;
    }
    let path = response.get("path").and_then(Value::as_str)?;
    if !path.starts_with('/') || path.chars().any(char::is_control) {
        return None;
    }
    let message = response
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("invalid app settings")
        .to_owned();
    let description =
        format!("A-LEX API returned {status} for {url}: {message} (settings field: {path})");
    Some(
        anyhow::Error::new(RemoteSettingsError {
            path: path.to_owned(),
            message,
        })
        .context(description),
    )
}

async fn open_settings_error(app_id: &str, error: anyhow::Error) -> anyhow::Result<()> {
    let remote_error = error.downcast_ref::<RemoteSettingsError>();
    let validation_error = error.downcast_ref::<SettingsValidationError>();
    let path = remote_error
        .map(|settings_error| settings_error.path.as_str())
        .or_else(|| validation_error.map(|settings_error| settings_error.path.as_str()));
    let message = remote_error
        .map(|settings_error| settings_error.message.clone())
        .or_else(|| validation_error.map(|settings_error| settings_error.to_string()));
    if let (Some(path), Some(message)) = (path, message) {
        terminal::warning(format!(
            "Settings error at {path}: {message}. Opening the matching app settings in your browser; sign in if prompted and press Ctrl+C when finished."
        ));
        crate::local_web::open_settings_page(app_id, path, &message).await?;
    }
    Err(error)
}

fn response_error(status: reqwest::StatusCode, url: &str, body: &str) -> String {
    if status == reqwest::StatusCode::METHOD_NOT_ALLOWED {
        return format!(
            "A-LEX API returned {status} for {url}: {} (the deployed API does not accept this HTTP method for the requested endpoint; confirm the configured URL points to the API service and redeploy the matching server version)",
            error_body(body)
        );
    }
    format!(
        "A-LEX API returned {status} for {url}: {}",
        error_body(body)
    )
}

fn error_body(body: &str) -> &str {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        "(empty response body)"
    } else {
        trimmed
    }
}

fn attachment_filename(response: &Response) -> anyhow::Result<String> {
    let header = response
        .headers()
        .get(CONTENT_DISPOSITION)
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| anyhow!("A-LEX verification response omitted its file name"))?;
    let filename = header
        .split("filename=\"")
        .nth(1)
        .and_then(|value| value.split('"').next())
        .filter(|name| !name.is_empty())
        .ok_or_else(|| anyhow!("A-LEX verification response had an invalid file name"))?;
    if FsPath::new(filename)
        .file_name()
        .and_then(|name| name.to_str())
        != Some(filename)
    {
        anyhow::bail!("A-LEX verification response contained an unsafe file name");
    }
    Ok(filename.to_owned())
}

fn validate_id(value: &str) -> anyhow::Result<()> {
    if value.is_empty()
        || value.len() > 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        anyhow::bail!("identifier must contain only letters, numbers, and hyphens");
    }
    Ok(())
}

fn value_string<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("-")
}

fn merge_config(target: &mut Value, patch: Value) {
    let Some(patch) = patch.as_object() else {
        return;
    };
    for (key, value) in patch {
        if value.is_object() && target.get(key).is_some_and(Value::is_object) {
            merge_config(
                target
                    .get_mut(key)
                    .expect("object presence was checked above"),
                value.clone(),
            );
        } else {
            target[key] = value.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_url_requires_secure_root_origin() {
        assert!(parse_server_url("https://alex.example.com").is_ok());
        assert!(parse_server_url("http://localhost:8080").is_ok());
        assert!(parse_server_url("http://alex.example.com").is_err());
        assert!(parse_server_url("https://alex.example.com/path").is_err());
    }

    #[test]
    fn api_endpoints_do_not_include_an_empty_path_segment() {
        let client =
            RemoteCli::new(parse_server_url("https://alex.example.com").unwrap(), None).unwrap();

        assert_eq!(
            client.endpoint("login").unwrap().as_str(),
            "https://alex.example.com/api/login"
        );
        assert_eq!(
            client.endpoint("apps/example-id").unwrap().as_str(),
            "https://alex.example.com/api/apps/example-id"
        );
    }

    #[test]
    fn identifiers_reject_path_segments() {
        assert!(validate_id("b4c37e1d-5c3a-41f1-9d14").is_ok());
        assert!(validate_id("../other-app").is_err());
        assert!(validate_id("app/name").is_err());
    }

    #[test]
    fn config_updates_merge_without_dropping_other_settings() {
        let mut current = json!({
            "splash":{"duration":1800},
            "onboarding_settings":{"primary_color":"#5B4DFF"}
        });
        merge_config(
            &mut current,
            json!({"splash":{"show_text":true},"onboarding_settings":{"button_color":"#123456"}}),
        );
        assert_eq!(current["splash"]["duration"], 1800);
        assert_eq!(current["splash"]["show_text"], true);
        assert_eq!(current["onboarding_settings"]["primary_color"], "#5B4DFF");
        assert_eq!(current["onboarding_settings"]["button_color"], "#123456");
    }

    #[test]
    fn method_not_allowed_errors_explain_empty_responses() {
        let detail = response_error(
            reqwest::StatusCode::METHOD_NOT_ALLOWED,
            "https://api.example.test/api/login",
            "",
        );
        assert!(detail.contains("A-LEX API returned 405 Method Not Allowed"));
        assert!(detail.contains("/api/login"));
        assert!(detail.contains("(empty response body)"));
        assert!(detail.contains("configured URL points to the API service"));
        assert_eq!(
            response_error(
                reqwest::StatusCode::BAD_REQUEST,
                "https://api.example.test/api/login",
                " rejected "
            ),
            "A-LEX API returned 400 Bad Request for https://api.example.test/api/login: rejected"
        );
    }

    #[test]
    fn structured_settings_errors_preserve_the_field_path() {
        let error = remote_settings_error(
            reqwest::StatusCode::BAD_REQUEST,
            "https://alex.example/api/apps/example",
            r#"{"error":"enter a GitHub repository URL","category":"settings","path":"/offline/repository"}"#,
        )
        .unwrap();
        assert!(format!("{error:#}").contains("/offline/repository"));
        assert_eq!(
            error
                .downcast_ref::<RemoteSettingsError>()
                .map(|error| error.path.as_str()),
            Some("/offline/repository")
        );
    }
}
