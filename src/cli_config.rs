use anyhow::{Context, anyhow};
use serde::{Deserialize, Serialize};
use std::{
    env,
    io::{self, Write},
    path::PathBuf,
};

#[derive(Deserialize, Serialize)]
pub(crate) struct SavedSession {
    pub server_url: String,
    pub cookie: String,
}

pub(crate) fn config_dir() -> anyhow::Result<PathBuf> {
    let home = env::var_os("USERPROFILE")
        .or_else(|| env::var_os("HOME"))
        .map(PathBuf::from)
        .ok_or_else(|| anyhow!("could not determine the current user's home directory"))?;
    Ok(home.join(".alex"))
}

pub(crate) fn server_url_file() -> anyhow::Result<PathBuf> {
    Ok(config_dir()?.join("server.txt"))
}

pub(crate) fn load_server_url() -> anyhow::Result<String> {
    let path = server_url_file()?;
    let content = std::fs::read_to_string(&path).with_context(|| {
        format!(
            "create {} and put your A-LEX API URL on its first line",
            path.display()
        )
    })?;
    let mut lines = content
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let url = lines
        .next()
        .ok_or_else(|| anyhow!("{} does not contain an API URL", path.display()))?;
    if lines.next().is_some() {
        anyhow::bail!(
            "{} should contain exactly one non-empty API URL line",
            path.display()
        );
    }
    Ok(url.to_owned())
}

pub(crate) fn load_session() -> anyhow::Result<SavedSession> {
    load_session_optional()?.ok_or_else(|| anyhow!("no saved A-LEX login; run `alex login` first"))
}

pub(crate) fn load_session_optional() -> anyhow::Result<Option<SavedSession>> {
    let path = session_file()?;
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(error)
                .with_context(|| format!("could not read saved login at {}", path.display()));
        }
    };
    serde_json::from_slice(&bytes).map(Some).with_context(|| {
        format!(
            "saved login at {} is invalid; run `alex login` again",
            path.display()
        )
    })
}

pub(crate) fn session_file() -> anyhow::Result<PathBuf> {
    Ok(config_dir()?.join("session.json"))
}

pub(crate) fn save_session(session: &SavedSession) -> anyhow::Result<()> {
    let directory = config_dir()?;
    std::fs::create_dir_all(&directory)
        .with_context(|| format!("could not create {}", directory.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700))
            .context("could not secure the A-LEX config directory")?;
    }
    let path = directory.join("session.json");
    let bytes = serde_json::to_vec(session).context("could not encode the login session")?;
    std::fs::write(&path, bytes)
        .with_context(|| format!("could not save login session to {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
            .context("could not secure the saved login session")?;
    }
    Ok(())
}

pub(crate) fn clear_session() -> anyhow::Result<()> {
    let path = config_dir()?.join("session.json");
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("could not remove {}", path.display())),
    }
}

pub(crate) fn prompt_email() -> anyhow::Result<String> {
    let mut email = String::new();
    print!("Email: ");
    io::stdout().flush()?;
    if io::stdin().read_line(&mut email)? == 0 {
        anyhow::bail!("no email was entered");
    }
    let email = email.trim().to_owned();
    if email.is_empty() {
        anyhow::bail!("email cannot be empty");
    }
    Ok(email)
}

pub(crate) fn prompt_password(prompt: &str) -> anyhow::Result<String> {
    let password =
        rpassword::prompt_password(prompt).context("could not read password securely")?;
    if password.is_empty() {
        anyhow::bail!("password cannot be empty");
    }
    Ok(password)
}
