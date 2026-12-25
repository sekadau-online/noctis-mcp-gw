use rusqlite::Connection;
use serde::{Deserialize, Serialize};

/// Jenis memori terstruktur untuk memisahkan keputusan, fakta, bugfix, checkpoint, & preferensi.
pub const VALID_KINDS: &[&str] = &["decision", "fact", "bugfix", "checkpoint", "preference"];

pub fn normalize_kind(raw: &str) -> Result<String, String> {
    let k = raw.trim().to_ascii_lowercase();
    if VALID_KINDS.contains(&k.as_str()) {
        Ok(k)
    } else {
        Err(format!("kind '{raw}' tidak valid; pilih salah satu dari {VALID_KINDS:?}"))
    }
}

/// Satu entri memori konteks dengan versi CAS & jejak agen penulis (`updated_by`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryRecord {
    pub project: String,
    pub key: String,
    pub kind: String,
    pub content: String,
    pub source: String,
    pub status: String,
    pub version: i64,
    pub updated_by: String,
    pub updated_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
}

/// Input untuk simpan/perbarui (`upsert`) memori konteks dengan optimistic concurrency check.
#[derive(Debug, Clone)]
pub struct UpsertMemory {
    pub project: String,
    pub key: String,
    pub kind: String,
    pub content: String,
    pub source: String,
    pub updated_by: String,
    pub expected_version: Option<i64>,
    /// Opsional masa berlaku detik (ideal untuk `checkpoint` sementara agar DB tetap bersih).
    pub ttl_secs: Option<u64>,
}

/// Satu lease/claim resource aktif untuk koordinasi anti-timpa antar agen.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClaimRecord {
    pub project: String,
    pub resource: String,
    pub owner: String,
    pub purpose: String,
    pub acquired_at: i64,
    pub expires_at: i64,
    pub remaining_secs: i64,
}

/// Statistik ringkas basis data memori & koordinasi untuk `gw_status`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct MemoryStats {
    pub active: usize,
    pub archived: usize,
    pub active_claims: usize,
    pub projects: Vec<String>,
}

/// Format portabel untuk `--export` dan `--import` antar mesin/proyek.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportBundle {
    pub format_version: u32,
    pub exported_at: i64,
    pub project_filter: Option<String>,
    pub records: Vec<MemoryRecord>,
}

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
    project     TEXT NOT NULL,
    resource    TEXT NOT NULL,
    owner       TEXT NOT NULL,
    purpose     TEXT NOT NULL DEFAULT '',
    acquired_at INTEGER NOT NULL,
    expires_at  INTEGER NOT NULL,
    PRIMARY KEY(project, resource)
);

CREATE VIRTUAL TABLE IF NOT EXISTS memories_fts USING fts5(
    project,
    key,
    kind,
    content,
    source,
    content='memories',
    content_rowid='id',
    tokenize='unicode61'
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

/// Migrasi idempoten untuk DB lama yang belum punya kolom `version` & `updated_by`.
pub fn migrate_schema(c: &Connection) -> Result<(), String> {
    let mut stmt = c
        .prepare("PRAGMA table_info(memories)")
        .map_err(|e| format!("gagal cek kolom memories: {e}"))?;
    let cols: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))
        .map_err(|e| e.to_string())?
        .flatten()
        .collect();
    if !cols.iter().any(|k| k == "version") {
        c.execute("ALTER TABLE memories ADD COLUMN version INTEGER NOT NULL DEFAULT 1", [])
            .map_err(|e| format!("gagal migrasi kolom version: {e}"))?;
    }
    if !cols.iter().any(|k| k == "updated_by") {
        c.execute("ALTER TABLE memories ADD COLUMN updated_by TEXT NOT NULL DEFAULT ''", [])
            .map_err(|e| format!("gagal migrasi kolom updated_by: {e}"))?;
    }
    if !cols.iter().any(|k| k == "expires_at") {
        c.execute("ALTER TABLE memories ADD COLUMN expires_at INTEGER", [])
            .map_err(|e| format!("gagal migrasi kolom expires_at: {e}"))?;
    }
    Ok(())
}
