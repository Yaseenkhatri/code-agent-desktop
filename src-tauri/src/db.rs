//! SQLite persistence: `agent.db` in the OS app-data directory.
//!
//! Uses sqlx runtime queries (no compile-time `query!` macros), so building
//! does not need a `DATABASE_URL`.

use sqlx::Row;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};
use std::collections::HashMap;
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

-- The full conversation (tool calls and results included) as JSON, saved
-- after every turn so a reopened chat continues with everything the agent
-- had read. `messages` above keeps only the visible prompts and replies.
CREATE TABLE IF NOT EXISTS session_state (
    session_id    TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
    messages_json TEXT NOT NULL,
    updated_at    INTEGER NOT NULL
);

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

CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

-- Per-model daily usage. `day` is days since the Unix epoch (UTC).
CREATE TABLE IF NOT EXISTS model_usage (
    day               INTEGER NOT NULL,
    model_key         TEXT NOT NULL,
    requests          INTEGER NOT NULL DEFAULT 0,
    prompt_tokens     INTEGER NOT NULL DEFAULT 0,
    completion_tokens INTEGER NOT NULL DEFAULT 0,
    failures          INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (day, model_key)
);

-- Rate-limit cooldowns, kept across restarts (daily quotas outlive a session).
CREATE TABLE IF NOT EXISTS model_cooldowns (
    model_key      TEXT PRIMARY KEY,
    cooldown_until INTEGER NOT NULL,
    reason         TEXT NOT NULL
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

pub async fn get_setting(pool: &SqlitePool, key: &str) -> Result<Option<String>, sqlx::Error> {
    let row = sqlx::query("SELECT value FROM settings WHERE key = ?")
        .bind(key)
        .fetch_optional(pool)
        .await?;
    Ok(row.map(|r| r.get("value")))
}

pub async fn set_setting(pool: &SqlitePool, key: &str, value: &str) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO settings (key, value) VALUES (?, ?)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    )
    .bind(key)
    .bind(value)
    .execute(pool)
    .await?;
    Ok(())
}

#[derive(Debug, Default, Clone, Copy)]
pub struct DailyUsage {
    pub requests: i64,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub failures: i64,
}

/// Adds one request (or one failure) to today's totals for a model.
pub async fn record_usage(
    pool: &SqlitePool,
    day: i64,
    model_key: &str,
    prompt_tokens: u64,
    completion_tokens: u64,
    failed: bool,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO model_usage (day, model_key, requests, prompt_tokens, completion_tokens, failures)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT(day, model_key) DO UPDATE SET
           requests = requests + excluded.requests,
           prompt_tokens = prompt_tokens + excluded.prompt_tokens,
           completion_tokens = completion_tokens + excluded.completion_tokens,
           failures = failures + excluded.failures",
    )
    .bind(day)
    .bind(model_key)
    .bind(i64::from(!failed))
    .bind(prompt_tokens as i64)
    .bind(completion_tokens as i64)
    .bind(i64::from(failed))
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn load_usage(
    pool: &SqlitePool,
    day: i64,
) -> Result<HashMap<String, DailyUsage>, sqlx::Error> {
    let rows = sqlx::query(
        "SELECT model_key, requests, prompt_tokens, completion_tokens, failures
         FROM model_usage WHERE day = ?",
    )
    .bind(day)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| {
            (
                r.get("model_key"),
                DailyUsage {
                    requests: r.get("requests"),
                    prompt_tokens: r.get("prompt_tokens"),
                    completion_tokens: r.get("completion_tokens"),
                    failures: r.get("failures"),
                },
            )
        })
        .collect())
}

pub async fn save_cooldown(
    pool: &SqlitePool,
    model_key: &str,
    until: i64,
    reason: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO model_cooldowns (model_key, cooldown_until, reason) VALUES (?, ?, ?)
         ON CONFLICT(model_key) DO UPDATE SET cooldown_until = excluded.cooldown_until, reason = excluded.reason",
    )
    .bind(model_key)
    .bind(until)
    .bind(reason)
    .execute(pool)
    .await?;
    Ok(())
}

/// Cooldowns still in force at `now`; expired rows are deleted.
pub async fn load_cooldowns(
    pool: &SqlitePool,
    now: i64,
) -> Result<Vec<(String, i64, String)>, sqlx::Error> {
    sqlx::query("DELETE FROM model_cooldowns WHERE cooldown_until <= ?")
        .bind(now)
        .execute(pool)
        .await?;
    let rows = sqlx::query("SELECT model_key, cooldown_until, reason FROM model_cooldowns")
        .fetch_all(pool)
        .await?;
    Ok(rows
        .into_iter()
        .map(|r| (r.get("model_key"), r.get("cooldown_until"), r.get("reason")))
        .collect())
}

pub async fn save_message(
    pool: &SqlitePool,
    session_id: &str,
    workspace_dir: &str,
    role: &str,
    content: &str,
    now_ms: i64,
) -> Result<(), sqlx::Error> {
    let title: String = content.chars().take(60).collect();
    sqlx::query(
        "INSERT INTO sessions (id, title, workspace_dir, created_at) VALUES (?, ?, ?, ?)
         ON CONFLICT(id) DO NOTHING",
    )
    .bind(session_id)
    .bind(&title)
    .bind(workspace_dir)
    .bind(now_ms)
    .execute(pool)
    .await?;
    sqlx::query("INSERT INTO messages (session_id, role, content, created_at) VALUES (?, ?, ?, ?)")
        .bind(session_id)
        .bind(role)
        .bind(content)
        .bind(now_ms)
        .execute(pool)
        .await?;
    Ok(())
}

/// In-memory database with the full schema, for tests.
/// One past chat, for the history list.
#[derive(Debug, Clone, serde::Serialize, PartialEq)]
pub struct SessionSummary {
    pub id: String,
    pub title: String,
    pub workspace_dir: String,
    pub created_at: i64,
    /// Time of the newest message, for "last used" sorting.
    pub updated_at: i64,
    pub message_count: i64,
}

/// Past chats, most recently used first. `workspace_dir` limits the list to
/// one project folder.
pub async fn list_sessions(
    pool: &SqlitePool,
    workspace_dir: Option<&str>,
    limit: i64,
) -> Result<Vec<SessionSummary>, sqlx::Error> {
    let rows = sqlx::query(
        "SELECT s.id, s.title, s.workspace_dir, s.created_at,
                COALESCE(MAX(m.created_at), s.created_at) AS updated_at,
                COUNT(m.id) AS message_count
         FROM sessions s LEFT JOIN messages m ON m.session_id = s.id
         WHERE ?1 IS NULL OR s.workspace_dir = ?1
         GROUP BY s.id
         ORDER BY updated_at DESC, s.created_at DESC
         LIMIT ?2",
    )
    .bind(workspace_dir)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| SessionSummary {
            id: r.get("id"),
            title: r.get("title"),
            workspace_dir: r.get("workspace_dir"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
            message_count: r.get("message_count"),
        })
        .collect())
}

/// The workspace folder a chat belongs to, if the chat exists.
pub async fn session_workspace(
    pool: &SqlitePool,
    session_id: &str,
) -> Result<Option<String>, sqlx::Error> {
    let row = sqlx::query("SELECT workspace_dir FROM sessions WHERE id = ?")
        .bind(session_id)
        .fetch_optional(pool)
        .await?;
    Ok(row.map(|r| r.get("workspace_dir")))
}

/// Visible prompts and replies of a chat, oldest first, as (role, content).
pub async fn load_session_messages(
    pool: &SqlitePool,
    session_id: &str,
) -> Result<Vec<(String, String)>, sqlx::Error> {
    let rows = sqlx::query("SELECT role, content FROM messages WHERE session_id = ? ORDER BY id")
        .bind(session_id)
        .fetch_all(pool)
        .await?;
    Ok(rows
        .into_iter()
        .map(|r| (r.get("role"), r.get("content")))
        .collect())
}

/// Saves a chat's full conversation (JSON) after a turn.
pub async fn save_session_state(
    pool: &SqlitePool,
    session_id: &str,
    messages_json: &str,
    now_ms: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO session_state (session_id, messages_json, updated_at) VALUES (?, ?, ?)
         ON CONFLICT(session_id) DO UPDATE SET
            messages_json = excluded.messages_json, updated_at = excluded.updated_at",
    )
    .bind(session_id)
    .bind(messages_json)
    .bind(now_ms)
    .execute(pool)
    .await?;
    Ok(())
}

/// A chat's full conversation (JSON), if one was saved. Chats from before
/// it was saved only have their visible messages.
pub async fn load_session_state(
    pool: &SqlitePool,
    session_id: &str,
) -> Result<Option<String>, sqlx::Error> {
    let row = sqlx::query("SELECT messages_json FROM session_state WHERE session_id = ?")
        .bind(session_id)
        .fetch_optional(pool)
        .await?;
    Ok(row.map(|r| r.get("messages_json")))
}

/// Deletes a chat and everything saved for it.
pub async fn delete_session(pool: &SqlitePool, session_id: &str) -> Result<(), sqlx::Error> {
    // Deleted explicitly too, in case foreign keys are off on a connection.
    for sql in [
        "DELETE FROM session_state WHERE session_id = ?",
        "DELETE FROM messages WHERE session_id = ?",
        "DELETE FROM sessions WHERE id = ?",
    ] {
        sqlx::query(sql).bind(session_id).execute(pool).await?;
    }
    Ok(())
}

#[cfg(test)]
pub async fn init_in_memory() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("in-memory sqlite");
    sqlx::raw_sql(SCHEMA).execute(&pool).await.expect("schema");
    pool
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn lists_reopens_and_deletes_chats() {
        let pool = init_in_memory().await;
        save_message(&pool, "s1", "/proj/a", "user", "Fix the login bug", 1_000)
            .await
            .unwrap();
        save_message(&pool, "s1", "/proj/a", "assistant", "Done.", 2_000)
            .await
            .unwrap();
        save_message(&pool, "s2", "/proj/b", "user", "Add tests", 1_500)
            .await
            .unwrap();

        let all = list_sessions(&pool, None, 50).await.unwrap();
        let ids: Vec<&str> = all.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["s1", "s2"], "newest activity first");
        assert_eq!(all[0].title, "Fix the login bug");
        assert_eq!(all[0].updated_at, 2_000);
        assert_eq!(all[0].message_count, 2);

        let only_b = list_sessions(&pool, Some("/proj/b"), 50).await.unwrap();
        assert_eq!(only_b.len(), 1);
        assert_eq!(
            session_workspace(&pool, "s2").await.unwrap().as_deref(),
            Some("/proj/b")
        );

        assert_eq!(
            load_session_messages(&pool, "s1").await.unwrap(),
            [
                ("user".into(), "Fix the login bug".into()),
                ("assistant".into(), "Done.".into())
            ]
        );
        assert_eq!(load_session_state(&pool, "s1").await.unwrap(), None);
        save_session_state(&pool, "s1", "[1]", 3_000).await.unwrap();
        save_session_state(&pool, "s1", "[2]", 4_000).await.unwrap();
        assert_eq!(
            load_session_state(&pool, "s1").await.unwrap().as_deref(),
            Some("[2]")
        );

        delete_session(&pool, "s1").await.unwrap();
        assert!(session_workspace(&pool, "s1").await.unwrap().is_none());
        assert!(load_session_state(&pool, "s1").await.unwrap().is_none());
        assert_eq!(list_sessions(&pool, None, 50).await.unwrap().len(), 1);
    }
}
