use crate::memory::lease_guard::LeaseGuard;
pub use crate::memory::migrations::{INIT_SQL, check_schema_version, migrate_schema};
use serde::{Deserialize, Serialize};

/// Versi skema SQLite saat ini (`PRAGMA user_version`); mencegah binary lama merusak DB versi lebih baru.
pub const SCHEMA_VERSION: u32 = 2;

/// Jenis memori terstruktur untuk memisahkan keputusan, fakta, bugfix, checkpoint, & preferensi.
pub const VALID_KINDS: &[&str] = &["decision", "fact", "bugfix", "checkpoint", "preference"];

pub fn normalize_kind(raw: &str) -> Result<String, String> {
    let k = raw.trim().to_ascii_lowercase();
    if VALID_KINDS.contains(&k.as_str()) {
        Ok(k)
    } else {
        Err(format!(
            "kind '{raw}' tidak valid; pilih salah satu dari {VALID_KINDS:?}"
        ))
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

/// Input untuk simpan/perbarui (`upsert`) memori konteks dengan strict CAS & fencing lease guard.
#[derive(Debug, Clone)]
pub struct UpsertMemory {
    pub project: String,
    pub key: String,
    pub kind: String,
    pub content: String,
    pub source: String,
    pub updated_by: String,
    pub expected_version: Option<i64>,
    pub force: bool,
    pub supersedes: Vec<String>,
    pub ttl_secs: Option<u64>,
    pub lease_guard: Option<LeaseGuard>,
    pub require_lease: bool,
}

/// Satu lease/claim resource aktif dengan fencing epoch monotonic, progres heartbeat, & hard cap.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClaimRecord {
    pub project: String,
    pub resource: String,
    pub owner: String,
    pub purpose: String,
    pub acquired_at: i64,
    pub expires_at: i64,
    pub remaining_secs: i64,
    pub lease_epoch: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub lease_token: String,
    pub state: String,
    pub max_expires_at: i64,
    pub hard_cap_remaining_secs: i64,
    pub progress_step: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub progress_hash: String,
    pub last_heartbeat_at: i64,
    pub require_progress: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub drain_by: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub drain_reason: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub holder_session: String,
    pub server_now: i64,
}

/// Ringkasan per proyek aktif (jumlah entri & timestamp pembaruan terakhir).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectSummary {
    pub project: String,
    pub active: usize,
    pub last_updated_at: i64,
}

/// Statistik ringkas basis data memori & koordinasi untuk `gw_status`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct MemoryStats {
    pub active: usize,
    pub archived: usize,
    pub active_claims: usize,
    pub projects: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub project_details: Vec<ProjectSummary>,
}

/// Format portabel untuk `--export` dan `--import` antar mesin/proyek.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportBundle {
    pub format_version: u32,
    pub exported_at: i64,
    pub project_filter: Option<String>,
    pub records: Vec<MemoryRecord>,
}
