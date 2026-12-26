use crate::memory::schema::SCHEMA_VERSION;
use rusqlite::Connection;

/// Skema SQLite WAL + FTS5 + tabel `claims` koordinasi multi-agent.
pub const INIT_SQL: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA busy_timeout = 3000;

CREATE TABLE IF NOT EXISTS memories (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    project    TEXT NOT NULL,
    key        TEXT NOT NULL,
    kind       TEXT NOT NULL,
    content    TEXT NOT NULL,
    source     TEXT NOT NULL DEFAULT '',
    status     TEXT NOT NULL DEFAULT 'active',
    version    INTEGER NOT NULL DEFAULT 1,
    updated_by TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    expires_at INTEGER,
    UNIQUE(project, key)
);

CREATE INDEX IF NOT EXISTS idx_memories_proj_status_upd
    ON memories(project, status, updated_at DESC);

CREATE TABLE IF NOT EXISTS claims (
    project           TEXT NOT NULL,
    resource          TEXT NOT NULL,
    owner             TEXT NOT NULL,
    purpose           TEXT NOT NULL DEFAULT '',
    acquired_at       INTEGER NOT NULL,
    expires_at        INTEGER NOT NULL,
    lease_epoch       INTEGER NOT NULL DEFAULT 1,
    lease_token       TEXT NOT NULL DEFAULT '',
    state             TEXT NOT NULL DEFAULT 'active',
    max_expires_at    INTEGER NOT NULL DEFAULT 0,
    progress_step     INTEGER NOT NULL DEFAULT 0,
    progress_hash     TEXT NOT NULL DEFAULT '',
    last_heartbeat_at INTEGER NOT NULL DEFAULT 0,
    require_progress  INTEGER NOT NULL DEFAULT 0,
    drain_by          TEXT NOT NULL DEFAULT '',
    drain_reason      TEXT NOT NULL DEFAULT '',
    holder_session    TEXT NOT NULL DEFAULT '',
    PRIMARY KEY(project, resource)
);

CREATE TABLE IF NOT EXISTS claim_epochs (
    project    TEXT NOT NULL,
    resource   TEXT NOT NULL,
    last_epoch INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(project, resource)
);

CREATE VIRTUAL TABLE IF NOT EXISTS memories_fts USING fts5(
    project, key, kind, content, source,
    content='memories', content_rowid='id', tokenize='unicode61'
);

CREATE TRIGGER IF NOT EXISTS memories_ai AFTER INSERT ON memories BEGIN
    INSERT INTO memories_fts(rowid, project, key, kind, content, source)
    VALUES (new.id, new.project, new.key, new.kind, new.content, new.source);
END;
CREATE TRIGGER IF NOT EXISTS memories_ad AFTER DELETE ON memories BEGIN
    INSERT INTO memories_fts(memories_fts, rowid, project, key, kind, content, source)
    VALUES ('delete', old.id, old.project, old.key, old.kind, old.content, old.source);
END;
CREATE TRIGGER IF NOT EXISTS memories_au AFTER UPDATE ON memories BEGIN
    INSERT INTO memories_fts(memories_fts, rowid, project, key, kind, content, source)
    VALUES ('delete', old.id, old.project, old.key, old.kind, old.content, old.source);
    INSERT INTO memories_fts(rowid, project, key, kind, content, source)
    VALUES (new.id, new.project, new.key, new.kind, new.content, new.source);
END;
"#;

/// Periksa `PRAGMA user_version` agar binary lama langsung menolak DB versi skema lebih baru.
pub fn check_schema_version(c: &Connection) -> Result<u32, String> {
    let ver: u32 = c
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| format!("gagal baca PRAGMA user_version: {e}"))?;
    if ver > SCHEMA_VERSION {
        return Err(format!(
            "skema memory_db versi v{ver} lebih baru dari binary ini (maks v{SCHEMA_VERSION}); upgrade noctis-mcp-gw sebelum membuka DB ini"
        ));
    }
    Ok(ver)
}

/// Migrasi idempoten untuk DB lama + pembaruan `PRAGMA user_version`.
pub fn migrate_schema(c: &Connection) -> Result<(), String> {
    let ver = check_schema_version(c)?;
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS claim_epochs (
            project TEXT NOT NULL, resource TEXT NOT NULL, last_epoch INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY(project, resource)
         );",
    )
    .map_err(|e| format!("gagal migrasi tabel claim_epochs: {e}"))?;
    for (col, ddl) in [
        ("version", "INTEGER NOT NULL DEFAULT 1"),
        ("updated_by", "TEXT NOT NULL DEFAULT ''"),
        ("expires_at", "INTEGER"),
    ] {
        ensure_column(c, "memories", col, ddl)?;
    }
    for (col, ddl) in [
        ("lease_epoch", "INTEGER NOT NULL DEFAULT 1"),
        ("lease_token", "TEXT NOT NULL DEFAULT ''"),
        ("state", "TEXT NOT NULL DEFAULT 'active'"),
        ("max_expires_at", "INTEGER NOT NULL DEFAULT 0"),
        ("progress_step", "INTEGER NOT NULL DEFAULT 0"),
        ("progress_hash", "TEXT NOT NULL DEFAULT ''"),
        ("last_heartbeat_at", "INTEGER NOT NULL DEFAULT 0"),
        ("require_progress", "INTEGER NOT NULL DEFAULT 0"),
        ("drain_by", "TEXT NOT NULL DEFAULT ''"),
        ("drain_reason", "TEXT NOT NULL DEFAULT ''"),
        ("holder_session", "TEXT NOT NULL DEFAULT ''"),
    ] {
        ensure_column(c, "claims", col, ddl)?;
    }
    let _ = c.execute_batch(
        "UPDATE claims SET max_expires_at = expires_at WHERE max_expires_at <= 0;
         UPDATE claims SET last_heartbeat_at = acquired_at WHERE last_heartbeat_at <= 0;",
    );
    if ver < SCHEMA_VERSION {
        c.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION};"))
            .map_err(|e| format!("gagal set PRAGMA user_version: {e}"))?;
    }
    Ok(())
}

fn ensure_column(c: &Connection, table: &str, col: &str, ddl: &str) -> Result<(), String> {
    let mut stmt = c
        .prepare(&format!("PRAGMA table_info({table})"))
        .map_err(|e| format!("gagal cek kolom {table}: {e}"))?;
    let exists = stmt
        .query_map([], |r| r.get::<_, String>(1))
        .map_err(|e| e.to_string())?
        .flatten()
        .any(|k| k == col);
    if !exists {
        c.execute(&format!("ALTER TABLE {table} ADD COLUMN {col} {ddl}"), [])
            .map_err(|e| format!("gagal migrasi kolom {table}.{col}: {e}"))?;
    }
    Ok(())
}
