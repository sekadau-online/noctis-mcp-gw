use crate::helpers::text_budget::truncate_utf8;
use crate::memory::schema::ClaimRecord;
use crate::memory::store::{MemoryStore, clean_id, now_secs};
use rusqlite::{OptionalExtension, params};

/// Operasi lease/claim atomik (`BEGIN IMMEDIATE`) untuk mencegah race condition antar agen.
impl MemoryStore {
    pub fn claim_acquire(
        &self,
        project: &str,
        resource: &str,
        owner: &str,
        purpose: &str,
        ttl_secs: u64,
    ) -> Result<ClaimRecord, String> {
        let proj = clean_id(project, "project")?;
        let res_id = clean_id(resource, "resource")?;
        let own = clean_id(owner, "owner")?;
        let purp = truncate_utf8(purpose.trim(), 200);
        let ttl = ttl_secs.clamp(15, 3_600) as i64;
        let now = now_secs();
        let exp = now + ttl;

        self.with_conn(|c| {
            c.execute_batch("BEGIN IMMEDIATE")
                .map_err(|e| format!("gagal mulai transaksi claim: {e}"))?;
            let result = (|| {
                // Hapus lease kadaluwarsa terlebih dulu agar tidak pernah deadlock.
                c.execute(
                    "DELETE FROM claims WHERE project = ?1 AND resource = ?2 AND expires_at <= ?3",
                    params![proj, res_id, now],
                )
                .map_err(|e| format!("gagal bersihkan claim expired: {e}"))?;

                let existing: Option<(String, String, i64)> = c
                    .query_row(
                        "SELECT owner, purpose, expires_at FROM claims WHERE project = ?1 AND resource = ?2",
                        params![proj, res_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()
                    .map_err(|e| format!("gagal cek claim: {e}"))?;

                if let Some((cur_owner, cur_purpose, cur_exp)) = existing {
                    if cur_owner != own {
                        let rem = (cur_exp - now).max(1);
                        return Err(format!(
                            "resource '{proj}/{res_id}' sedang di-claim oleh '{cur_owner}' (sisa {rem}s, tujuan: '{cur_purpose}')"
                        ));
                    }
                    c.execute(
                        "UPDATE claims SET purpose = ?1, expires_at = ?2 WHERE project = ?3 AND resource = ?4",
                        params![purp, exp, proj, res_id],
                    )
                    .map_err(|e| format!("gagal perpanjang claim: {e}"))?;
                } else {
                    c.execute(
                        "INSERT INTO claims (project, resource, owner, purpose, acquired_at, expires_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                        params![proj, res_id, own, purp, now, exp],
                    )
                    .map_err(|e| format!("gagal simpan claim: {e}"))?;
                }
                Ok(ClaimRecord {
                    project: proj,
                    resource: res_id,
                    owner: own,
                    purpose: purp,
                    acquired_at: now,
                    expires_at: exp,
                    remaining_secs: ttl,
                })
            })();
            match result {
                Ok(rec) => {
                    c.execute_batch("COMMIT").map_err(|e| format!("gagal commit claim: {e}"))?;
                    Ok(rec)
                }
                Err(e) => {
                    let _ = c.execute_batch("ROLLBACK");
                    Err(e)
                }
            }
        })
    }

    pub fn claim_release(
        &self,
        project: &str,
        resource: &str,
        owner: &str,
        force: bool,
    ) -> Result<bool, String> {
        let proj = clean_id(project, "project")?;
        let res_id = clean_id(resource, "resource")?;
        let own = clean_id(owner, "owner")?;
        self.with_conn(|c| {
            let n = if force {
                c.execute(
                    "DELETE FROM claims WHERE project = ?1 AND resource = ?2",
                    params![proj, res_id],
                )
            } else {
                let cur: Option<String> = c
                    .query_row(
                        "SELECT owner FROM claims WHERE project = ?1 AND resource = ?2",
                        params![proj, res_id],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(|e| e.to_string())?;
                if let Some(ref cur_owner) = cur
                    && cur_owner != &own {
                        return Err(format!(
                            "tidak boleh melepas claim milik '{cur_owner}' (pemanggil: '{own}')"
                        ));
                    }
                c.execute(
                    "DELETE FROM claims WHERE project = ?1 AND resource = ?2 AND owner = ?3",
                    params![proj, res_id, own],
                )
            }
            .map_err(|e| format!("gagal lepas claim: {e}"))?;
            Ok(n > 0)
        })
    }

    pub fn claim_list(&self, project: &str) -> Result<Vec<ClaimRecord>, String> {
        let proj = clean_id(project, "project")?;
        self.claim_list_filtered(Some(&proj))
    }

    /// Daftar seluruh claim aktif lintas proyek (untuk dashboard monitor; dibersihkan bila expired).
    pub fn claim_list_all(&self) -> Result<Vec<ClaimRecord>, String> {
        self.claim_list_filtered(None)
    }

    fn claim_list_filtered(&self, project: Option<&str>) -> Result<Vec<ClaimRecord>, String> {
        let now = now_secs();
        self.with_conn(|c| {
            let _ = c.execute("DELETE FROM claims WHERE expires_at <= ?1", params![now]);
            let mut stmt = c
                .prepare(
                    "SELECT project, resource, owner, purpose, acquired_at, expires_at
                     FROM claims
                     WHERE expires_at > ?1 AND (?2 IS NULL OR project = ?2)
                     ORDER BY project, resource",
                )
                .map_err(|e| format!("gagal list claims: {e}"))?;
            let rows = stmt
                .query_map(params![now, project], |r| {
                    let exp: i64 = r.get(5)?;
                    Ok(ClaimRecord {
                        project: r.get(0)?,
                        resource: r.get(1)?,
                        owner: r.get(2)?,
                        purpose: r.get(3)?,
                        acquired_at: r.get(4)?,
                        expires_at: exp,
                        remaining_secs: (exp - now).max(0),
                    })
                })
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claim_blocks_second_agent_until_released() {
        let p = std::env::temp_dir().join(format!("noctis_claim_test_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&p);
        let store = MemoryStore::new(p.clone());

        let c1 = store.claim_acquire("proj", "src/chart.ts", "agent-a", "fix label", 120).unwrap();
        assert_eq!(c1.owner, "agent-a");
        assert!(store.claim_acquire("proj", "src/chart.ts", "agent-b", "refactor", 120).is_err());
        assert!(store.claim_release("proj", "src/chart.ts", "agent-b", false).is_err());
        assert!(store.claim_release("proj", "src/chart.ts", "agent-a", false).unwrap());
        assert!(store.claim_acquire("proj", "src/chart.ts", "agent-b", "refactor", 120).is_ok());
        let _ = std::fs::remove_file(&p);
    }
}
