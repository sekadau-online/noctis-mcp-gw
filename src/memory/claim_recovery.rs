use crate::memory::lease_guard::{bump_epoch_tx, purge_expired_claims_tx, sqlite_now_secs};
use crate::memory::store::{MemoryStore, clean_id};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use std::collections::BTreeSet;
use std::path::Path;

/// Konflik claim yang ditemukan oleh `--check-claims` (untuk pre-commit / guard di luar gateway).
#[derive(Debug, Clone, Serialize)]
pub struct ClaimConflict {
    pub project: String,
    pub resource: String,
    pub owner: String,
    pub purpose: String,
    pub lease_epoch: i64,
    pub remaining_secs: i64,
}

/// Cek apakah sesi `stdio:<pid>` sudah mati di OS (hanya ketika `/proc` tersedia di Linux).
pub fn is_holder_session_dead(session: &str) -> bool {
    let Some(pid_str) = session.trim().strip_prefix("stdio:") else {
        return false;
    };
    let Ok(pid) = pid_str.parse::<u32>() else {
        return false;
    };
    if pid == 0 || pid == std::process::id() {
        return false;
    }
    let proc_root = Path::new("/proc");
    if !proc_root.is_dir() {
        return false;
    }
    !proc_root.join(pid.to_string()).exists()
}

/// Konteks pelanggaran urutan leksikografis untuk menyusun pesan pemulihan terstruktur.
pub struct DeadlockInfo<'a> {
    pub owner: &'a str,
    pub project: &'a str,
    pub violator: &'a str,
    pub max_p: &'a str,
    pub max_r: &'a str,
    pub held: &'a [(String, String)],
    pub requested: &'a [String],
    pub backoff_ms: u64,
    pub extra: &'a str,
}

/// Format pesan error terstruktur untuk pelanggaran urutan leksikografis agar AI cepat pulih.
pub fn format_deadlock_error(d: &DeadlockInfo<'_>) -> String {
    let mut suggested: BTreeSet<String> = d.requested.iter().cloned().collect();
    for (p, r) in d.held {
        if p == d.project {
            suggested.insert(r.clone());
        }
    }
    let held_list: Vec<String> = d.held.iter().map(|(p, r)| format!("{p}/{r}")).collect();
    let sug_vec: Vec<String> = suggested.into_iter().collect();
    format!(
        "DEADLOCK_ORDER_VIOLATION: agen '{}' sudah memegang '{}/{}' sehingga dilarang meminta '{}/{}' (wajib urutan leksikografis atau claim atomik via 'resources'){}; retry_after_ms={}; currently_held={held_list:?}; suggested_resources={sug_vec:?}; next_action=\"release(release_all=true) lalu acquire(resources=suggested_resources)\"",
        d.owner, d.max_p, d.max_r, d.project, d.violator, d.extra, d.backoff_ms
    )
}

/// Format pesan error ketika agen mencoba acquire resource yang sudah dipegang dirinya sendiri.
pub fn format_own_claim_error(
    project: &str,
    resource: &str,
    owner: &str,
    epoch: i64,
    state: &str,
    remaining_secs: i64,
    extra: &str,
) -> String {
    format!(
        "resource '{project}/{resource}' sudah dipegang oleh '{owner}' (epoch {epoch}, state={state}, sisa {remaining_secs}s); gunakan action='renew' dengan lease_token, atau sertakan reclaim_own=true bila sesi baru pulih dari hang/compaction{extra}"
    )
}

impl MemoryStore {
    /// Lepas semua claim milik `(owner, holder_session)` lintas proyek dan naikkan `lease_epoch`.
    pub fn claim_release_by_session(
        &self,
        owner: &str,
        holder_session: &str,
    ) -> Result<Vec<(String, String)>, String> {
        let own = clean_id(owner, "owner")?;
        let sid = holder_session.trim();
        if sid.is_empty() {
            return Ok(Vec::new());
        }
        self.with_conn(|c| {
            c.execute_batch("BEGIN IMMEDIATE")
                .map_err(|e| format!("gagal mulai transaksi release-session: {e}"))?;
            let res = (|| {
                let mut stmt = c
                    .prepare(
                        "SELECT project, resource FROM claims
                         WHERE owner = ?1 AND holder_session = ?2
                         ORDER BY project, resource",
                    )
                    .map_err(|e| e.to_string())?;
                let held: Vec<(String, String)> = stmt
                    .query_map(params![own, sid], |r| Ok((r.get(0)?, r.get(1)?)))
                    .map_err(|e| e.to_string())?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| e.to_string())?;
                for (p, r) in &held {
                    c.execute(
                        "DELETE FROM claims WHERE project = ?1 AND resource = ?2 AND owner = ?3 AND holder_session = ?4",
                        params![p, r, own, sid],
                    )
                    .map_err(|e| format!("gagal lepas claim sesi: {e}"))?;
                    let _ = bump_epoch_tx(c, p, r)?;
                }
                Ok(held)
            })();
            match res {
                Ok(list) => {
                    c.execute_batch("COMMIT").map_err(|e| format!("gagal commit release-session: {e}"))?;
                    Ok(list)
                }
                Err(e) => {
                    let _ = c.execute_batch("ROLLBACK");
                    Err(e)
                }
            }
        })
    }

    /// Cek apakah daftar path/resource sedang di-claim aktif oleh agen lain (untuk CLI `--check-claims`).
    pub fn check_claim_conflicts(
        &self,
        project: &str,
        caller_owner: &str,
        resources: &[String],
    ) -> Result<Vec<ClaimConflict>, String> {
        let proj = clean_id(project, "project")?;
        let own = caller_owner.trim();
        self.with_conn(|c| {
            let now = sqlite_now_secs(c)?;
            let _ = purge_expired_claims_tx(c, &proj, None, now)?;
            let mut conflicts = Vec::new();
            let mut seen = BTreeSet::new();
            for raw in resources {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let mut candidates = vec![trimmed.to_string()];
                if let Some(stripped) = trimmed.strip_prefix("file:") {
                    candidates.push(stripped.to_string());
                } else if !trimmed.contains(':') {
                    candidates.push(format!("file:{trimmed}"));
                }
                for cand in candidates {
                    if !seen.insert(cand.clone()) {
                        continue;
                    }
                    let row: Option<(String, String, i64, i64, String)> = c
                        .query_row(
                            "SELECT owner, purpose, lease_epoch, expires_at, holder_session
                             FROM claims WHERE project = ?1 AND resource = ?2",
                            params![proj, cand],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                        )
                        .optional()
                        .map_err(|e| format!("gagal cek claim: {e}"))?;
                    if let Some((owner, purpose, lease_epoch, expires_at, holder_session)) = row
                        && owner != own
                        && !is_holder_session_dead(&holder_session)
                    {
                        conflicts.push(ClaimConflict {
                            project: proj.clone(),
                            resource: cand,
                            owner,
                            purpose,
                            lease_epoch,
                            remaining_secs: (expires_at - now).max(0),
                        });
                    }
                }
            }
            Ok(conflicts)
        })
    }

    /// Jalankan background task pembersihan memori & claim kadaluwarsa secara periodik.
    pub fn spawn_auto_purge(&self, interval_secs: u64) {
        if interval_secs == 0 {
            return;
        }
        let store = self.clone();
        let period = std::time::Duration::from_secs(interval_secs.max(30));
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(period);
            tick.tick().await;
            loop {
                tick.tick().await;
                let _ = store.purge_expired();
            }
        });
    }
}
