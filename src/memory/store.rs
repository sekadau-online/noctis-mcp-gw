use crate::helpers::text_budget::truncate_utf8;
use crate::memory::lease_guard::{
    LeaseGuard, sqlite_now_secs, verify_lease_tx, verify_no_active_claim_tx,
};
use crate::memory::query::{purge_expired_db, read_stats, recall_rows, vacuum_db};
use crate::memory::schema::{
    INIT_SQL, MemoryRecord, MemoryStats, UpsertMemory, migrate_schema, normalize_kind,
};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Store memori konteks & koordinasi berbasis SQLite WAL + FTS5 (pembukaan *lazy*).
#[derive(Clone)]
pub struct MemoryStore {
    db_path: PathBuf,
    conn: Arc<Mutex<Option<Connection>>>,
}

impl MemoryStore {
    pub fn new(db_path: PathBuf) -> Self {
        Self { db_path, conn: Arc::new(Mutex::new(None)) }
    }

    pub(crate) fn with_conn<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut guard = self.conn.lock().map_err(|_| "lock memory store rusak".to_string())?;
        if guard.is_none() {
            if let Some(parent) = self.db_path.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("gagal buat folder memory_db: {e}"))?;
            }
            let c = Connection::open(&self.db_path)
                .map_err(|e| format!("gagal buka memory_db {}: {e}", self.db_path.display()))?;
            c.execute_batch(INIT_SQL)
                .map_err(|e| format!("gagal inisialisasi skema SQLite FTS5: {e}"))?;
            migrate_schema(&c)?;
            *guard = Some(c);
        }
        f(guard.as_ref().unwrap())
    }

    /// Simpan/perbarui memori secara atomik (`BEGIN IMMEDIATE`) dengan optimistic CAS & fencing lease guard.
    pub fn upsert(&self, item: UpsertMemory, max_content_bytes: usize) -> Result<MemoryRecord, String> {
        let project = clean_id(&item.project, "project")?;
        let key = clean_id(&item.key, "key")?;
        let kind = normalize_kind(&item.kind)?;
        let content_trimmed = item.content.trim();
        if content_trimmed.is_empty() {
            return Err("content memori tidak boleh kosong".into());
        }
        let content = truncate_utf8(content_trimmed, max_content_bytes);
        let source = truncate_utf8(item.source.trim(), 240);
        let updated_by = truncate_utf8(item.updated_by.trim(), 80);

        self.with_conn(|c| {
            c.execute_batch("BEGIN IMMEDIATE")
                .map_err(|e| format!("gagal mulai transaksi: {e}"))?;
            let res = (|| {
                let now = sqlite_now_secs(c)?;
                let expires_at = item.ttl_secs.map(|t| now + t.clamp(60, 365 * 86_400) as i64);
                enforce_mem_fence_tx(c, &project, &key, item.lease_guard.as_ref(), item.require_lease, now)?;

                let existing: Option<(i64, String)> = c
                    .query_row(
                        "SELECT version, updated_by FROM memories WHERE project = ?1 AND key = ?2",
                        params![project, key],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()
                    .map_err(|e| format!("gagal cek versi memori: {e}"))?;

                if let Some(exp) = item.expected_version {
                    match &existing {
                        Some((cur, by)) if *cur != exp => {
                            return Err(format!(
                                "409 CAS_CONFLICT: konflik versi memori '{project}/{key}': expected v{exp}, aktual v{cur} (diubah oleh '{by}')"
                            ));
                        }
                        None if exp != 0 => {
                            return Err(format!(
                                "409 CAS_CONFLICT: konflik versi memori '{project}/{key}': expected v{exp}, tetapi entri belum ada"
                            ));
                        }
                        _ => {}
                    }
                }

                let next_ver = existing.map(|(v, _)| v + 1).unwrap_or(1);
                c.execute(
                    "INSERT INTO memories (project, key, kind, content, source, status, version, updated_by, created_at, updated_at, expires_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, 'active', ?6, ?7, ?8, ?8, ?9)
                     ON CONFLICT(project, key) DO UPDATE SET
                       kind = excluded.kind, content = excluded.content, source = excluded.source,
                       status = 'active', version = excluded.version, updated_by = excluded.updated_by,
                       updated_at = excluded.updated_at, expires_at = excluded.expires_at",
                    params![project, key, kind, content, source, next_ver, updated_by, now, expires_at],
                )
                .map_err(|e| format!("gagal simpan memori: {e}"))?;

                Ok(MemoryRecord {
                    project, key, kind, content, source, status: "active".into(),
                    version: next_ver, updated_by, updated_at: now, expires_at,
                })
            })();
            match res {
                Ok(rec) => { c.execute_batch("COMMIT").map_err(|e| format!("gagal commit: {e}"))?; Ok(rec) }
                Err(e) => { let _ = c.execute_batch("ROLLBACK"); Err(e) }
            }
        })
    }

    pub fn archive(&self, project: &str, key: &str, updated_by: &str) -> Result<bool, String> {
        self.archive_fenced(project, key, updated_by, None, false)
    }

    /// Arsipkan memori secara atomik (`BEGIN IMMEDIATE`) dengan verifikasi fencing token bila diperlukan.
    pub fn archive_fenced(
        &self,
        project: &str,
        key: &str,
        updated_by: &str,
        lease_guard: Option<&LeaseGuard>,
        require_lease: bool,
    ) -> Result<bool, String> {
        let proj = clean_id(project, "project")?;
        let k = clean_id(key, "key")?;
        let by = truncate_utf8(updated_by.trim(), 80);
        self.with_conn(|c| {
            c.execute_batch("BEGIN IMMEDIATE")
                .map_err(|e| format!("gagal mulai transaksi archive: {e}"))?;
            let res = (|| {
                let now = sqlite_now_secs(c)?;
                enforce_mem_fence_tx(c, &proj, &k, lease_guard, require_lease, now)?;
                let n = c
                    .execute(
                        "UPDATE memories SET status = 'archived', version = version + 1, updated_by = ?1, updated_at = ?2
                         WHERE project = ?3 AND key = ?4 AND status = 'active'",
                        params![by, now, proj, k],
                    )
                    .map_err(|e| format!("gagal arsipkan memori: {e}"))?;
                Ok(n > 0)
            })();
            match res {
                Ok(ok) => { c.execute_batch("COMMIT").map_err(|e| format!("gagal commit archive: {e}"))?; Ok(ok) }
                Err(e) => { let _ = c.execute_batch("ROLLBACK"); Err(e) }
            }
        })
    }

    pub fn recall(
        &self,
        project: Option<&str>,
        kind: Option<&str>,
        query: Option<&str>,
        limit: usize,
    ) -> Result<Vec<MemoryRecord>, String> {
        self.with_conn(|c| recall_rows(c, project, kind, query, limit))
    }

    /// Bersihkan memori & claim yang sudah kadaluwarsa secara ringan (tanpa full VACUUM).
    pub fn purge_expired(&self) -> Result<(usize, usize), String> {
        self.with_conn(purge_expired_db)
    }

    /// Bersihkan memori & claim yang sudah kadaluwarsa lalu padatkan berkas SQLite (`VACUUM`).
    pub fn vacuum(&self) -> Result<(usize, usize), String> {
        self.with_conn(vacuum_db)
    }

    pub fn stats_if_exists(&self) -> MemoryStats {
        if let Ok(guard) = self.conn.lock()
            && let Some(c) = guard.as_ref()
        {
            return read_stats(c).unwrap_or_default();
        }
        if !self.db_path.exists() {
            return MemoryStats::default();
        }
        self.with_conn(read_stats).unwrap_or_default()
    }
}

fn enforce_mem_fence_tx(
    c: &Connection,
    project: &str,
    key: &str,
    lease_guard: Option<&LeaseGuard>,
    require_lease: bool,
    now: i64,
) -> Result<(), String> {
    if let Some(guard) = lease_guard {
        verify_lease_tx(c, project, guard, now).map(|_| ())
    } else if require_lease {
        Err(format!(
            "409 CAS_CONFLICT: mutasi memori '{project}/{key}' wajib membawa (resource, lease_token) aktif"
        ))
    } else {
        let mem_key = format!("mem:{key}");
        verify_no_active_claim_tx(c, project, &[key, &mem_key], now)
    }
}

pub(crate) fn clean_id(raw: &str, field: &str) -> Result<String, String> {
    let s = raw.trim();
    if s.is_empty() || s.len() > 120 {
        return Err(format!("{field} wajib 1..=120 karakter"));
    }
    Ok(s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(content: &str, by: &str, exp: Option<i64>, ttl: Option<u64>) -> UpsertMemory {
        UpsertMemory {
            project: "p1".into(), key: "k1".into(), kind: "decision".into(),
            content: content.into(), source: "doc".into(), updated_by: by.into(),
            expected_version: exp, ttl_secs: ttl, lease_guard: None, require_lease: false,
        }
    }

    #[test]
    fn cas_version_blocks_stale_overwrite_and_tracks_author() {
        let p = std::env::temp_dir().join(format!("noctis_cas_test_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&p);
        let store = MemoryStore::new(p.clone());

        let v1 = store.upsert(entry("versi pertama", "agent-a", Some(0), None), 2048).unwrap();
        assert_eq!(v1.version, 1);
        let v2 = store.upsert(entry("versi kedua", "agent-b", Some(1), Some(3600)), 2048).unwrap();
        assert_eq!((v2.version, v2.updated_by.as_str()), (2, "agent-b"));
        assert!(v2.expires_at.is_some());

        let conflict = store.upsert(entry("timpaan basi", "agent-a", Some(1), None), 2048);
        assert!(conflict.unwrap_err().contains("CAS_CONFLICT"));
        assert_eq!(store.vacuum().unwrap(), (0, 0));
        let _ = std::fs::remove_file(&p);
        assert_eq!(store.stats_if_exists().active, 1);
    }
}
