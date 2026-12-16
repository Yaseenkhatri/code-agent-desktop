//! SQLite persistence: `agent.db` in the OS app-data directory.
//!
//! Uses sqlx runtime queries (no compile-time `query!` macros), so building
//! does not need a `DATABASE_URL`.

use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};
use std::path::Path;

/// Schema applied on every startup. Every statement must be idempotent.
const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS sessions (
    id            TEXT PRIMARY KEY,
    title         TEXT NOT NULL,
    workspace_dir TEXT NOT NULL,
    created_at    INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS messages (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    role       TEXT NOT NULL CHECK (role IN ('system', 'user', 'assistant', 'tool')),
    content    TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_messages_session ON messages(session_id, id);

CREATE TABLE IF NOT EXISTS workspaces (
    path       TEXT PRIMARY KEY,
    label      TEXT,
    last_used  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS mcp_servers (
    name      TEXT PRIMARY KEY,
    transport TEXT NOT NULL CHECK (transport IN ('stdio', 'sse')),
    command   TEXT NOT NULL,
    args_json TEXT NOT NULL DEFAULT '[]',
    enabled   INTEGER NOT NULL DEFAULT 1
);
"#;

/// Opens (creating if needed) `agent.db` inside `app_data_dir` and applies the schema.
pub async fn init(app_data_dir: &Path) -> Result<SqlitePool, sqlx::Error> {
    std::fs::create_dir_all(app_data_dir).map_err(sqlx::Error::Io)?;

    let options = SqliteConnectOptions::new()
        .filename(app_data_dir.join("agent.db"))
        .create_if_missing(true)
        .foreign_keys(true);

    let pool = SqlitePoolOptions::new()
        .max_connections(4)
        .connect_with(options)
        .await?;

    sqlx::raw_sql(SCHEMA).execute(&pool).await?;
    Ok(pool)
}
