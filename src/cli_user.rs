use super::*;

pub(super) async fn cli_user(db: &MySqlPool) -> anyhow::Result<String> {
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
