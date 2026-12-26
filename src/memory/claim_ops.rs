use crate::helpers::auth::ct_eq;
use crate::memory::lease_guard::sqlite_now_secs;
use crate::memory::schema::ClaimRecord;
use crate::memory::store::{MemoryStore, clean_id};
use rusqlite::{OptionalExtension, params};

/// Operasi pelepasan lock (`release`, `release_many`, `release_owner_all`) & daftar claim aktif.
impl MemoryStore {
    pub fn claim_release(
        &self,
        project: &str,
        resource: &str,
        owner: &str,
        force: bool,
    ) -> Result<bool, String> {
        self.claim_release_fenced(project, resource, owner, None, force)
    }

    /// Lepas claim milik sendiri (verifikasi `lease_token` bila disertakan) atau putus paksa (`force=true`).
    pub fn claim_release_fenced(
        &self,
        project: &str,
        resource: &str,
        owner: &str,
        lease_token: Option<&str>,
        force: bool,
    ) -> Result<bool, String> {
        if force {
            return self.claim_break(project, resource, owner, "force release").map(|r| r.broken);
        }
        let proj = clean_id(project, "project")?;
        let res_id = clean_id(resource, "resource")?;
        let own = clean_id(owner, "owner")?;
        self.with_conn(|c| {
            let cur: Option<(String, String)> = c
                .query_row(
                    "SELECT owner, lease_token FROM claims WHERE project = ?1 AND resource = ?2",
                    params![proj, res_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(|e| e.to_string())?;
            let Some((cur_owner, cur_tok)) = cur else {
                return Ok(false);
            };
            if cur_owner != own {
                return Err(format!(
                    "tidak boleh melepas claim milik '{cur_owner}' (pemanggil: '{own}')"
                ));
            }
            if let Some(tok) = lease_token.map(str::trim).filter(|s| !s.is_empty())
                && !ct_eq(cur_tok.as_bytes(), tok.as_bytes())
            {
                return Err(format!(
                    "409 CAS_CONFLICT: lease_token tidak cocok saat melepas '{proj}/{res_id}'"
                ));
            }
            let n = c
                .execute(
                    "DELETE FROM claims WHERE project = ?1 AND resource = ?2 AND owner = ?3",
                    params![proj, res_id, own],
                )
                .map_err(|e| format!("gagal lepas claim: {e}"))?;
            Ok(n > 0)
        })
    }

    /// Lepas banyak claim milik agen yang sama dalam 1 transaksi atomik.
    pub fn claim_release_many(
        &self,
        project: &str,
        resources: &[String],
        owner: &str,
    ) -> Result<Vec<String>, String> {
        let proj = clean_id(project, "project")?;
        let own = clean_id(owner, "owner")?;
        let mut cleaned = Vec::with_capacity(resources.len());
        for r in resources {
            cleaned.push(clean_id(r, "resource")?);
        }
        self.with_conn(|c| {
            c.execute_batch("BEGIN IMMEDIATE")
                .map_err(|e| format!("gagal mulai transaksi release-many: {e}"))?;
            let res = (|| {
                let mut released = Vec::new();
                for res_id in cleaned {
                    let cur: Option<String> = c
                        .query_row(
                            "SELECT owner FROM claims WHERE project = ?1 AND resource = ?2",
                            params![proj, res_id],
                            |r| r.get(0),
                        )
                        .optional()
                        .map_err(|e| e.to_string())?;
                    if let Some(cur_owner) = cur {
                        if cur_owner != own {
                            return Err(format!(
                                "tidak boleh melepas claim '{proj}/{res_id}' milik '{cur_owner}' (pemanggil: '{own}')"
                            ));
                        }
                        c.execute(
                            "DELETE FROM claims WHERE project = ?1 AND resource = ?2 AND owner = ?3",
                            params![proj, res_id, own],
                        )
                        .map_err(|e| format!("gagal lepas claim: {e}"))?;
                        released.push(res_id);
                    }
                }
                Ok(released)
            })();
            match res {
                Ok(list) => {
                    c.execute_batch("COMMIT").map_err(|e| format!("gagal commit release-many: {e}"))?;
                    Ok(list)
                }
                Err(e) => {
                    let _ = c.execute_batch("ROLLBACK");
                    Err(e)
                }
            }
        })
    }

    /// Lepas semua claim milik agen pada satu proyek (recovery deadlock / backoff).
    pub fn claim_release_owner_all(&self, project: &str, owner: &str) -> Result<Vec<String>, String> {
        let proj = clean_id(project, "project")?;
        let own = clean_id(owner, "owner")?;
        self.with_conn(|c| {
            let mut stmt = c
                .prepare("SELECT resource FROM claims WHERE project = ?1 AND owner = ?2 ORDER BY resource")
                .map_err(|e| e.to_string())?;
            let held: Vec<String> = stmt
                .query_map(params![proj, own], |r| r.get(0))
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
            if !held.is_empty() {
                c.execute("DELETE FROM claims WHERE project = ?1 AND owner = ?2", params![proj, own])
                    .map_err(|e| format!("gagal lepas semua claim: {e}"))?;
            }
            Ok(held)
        })
    }

    pub fn claim_list(&self, project: &str) -> Result<Vec<ClaimRecord>, String> {
        let proj = clean_id(project, "project")?;
        self.claim_list_filtered(Some(&proj))
    }

    /// Daftar seluruh claim aktif lintas proyek (`lease_token` selalu disembunyikan).
    pub fn claim_list_all(&self) -> Result<Vec<ClaimRecord>, String> {
        self.claim_list_filtered(None)
    }

    fn claim_list_filtered(&self, project: Option<&str>) -> Result<Vec<ClaimRecord>, String> {
        self.with_conn(|c| {
            let now = sqlite_now_secs(c)?;
            let _ = c.execute(
                "DELETE FROM claims WHERE expires_at <= ?1 OR (max_expires_at > 0 AND max_expires_at <= ?1)",
                params![now],
            );
            let mut stmt = c
                .prepare(
                    "SELECT project, resource, owner, purpose, acquired_at, expires_at,
                            lease_epoch, state, max_expires_at, progress_step, progress_hash,
                            last_heartbeat_at, require_progress, drain_by, drain_reason, holder_session
                     FROM claims
                     WHERE expires_at > ?1 AND (max_expires_at <= 0 OR max_expires_at > ?1)
                       AND (?2 IS NULL OR project = ?2)
                     ORDER BY project, resource",
                )
                .map_err(|e| format!("gagal list claims: {e}"))?;
            let rows = stmt
                .query_map(params![now, project], |r| {
                    let exp: i64 = r.get(5)?;
                    let max_exp_raw: i64 = r.get(8)?;
                    let max_exp = if max_exp_raw > 0 { max_exp_raw } else { exp };
                    let req_prog: i32 = r.get(12)?;
                    Ok(ClaimRecord {
                        project: r.get(0)?,
                        resource: r.get(1)?,
                        owner: r.get(2)?,
                        purpose: r.get(3)?,
                        acquired_at: r.get(4)?,
                        expires_at: exp,
                        remaining_secs: (exp - now).max(0),
                        lease_epoch: r.get(6)?,
                        lease_token: String::new(),
                        state: r.get(7)?,
                        max_expires_at: max_exp,
                        hard_cap_remaining_secs: (max_exp - now).max(0),
                        progress_step: r.get(9)?,
                        progress_hash: r.get(10)?,
                        last_heartbeat_at: r.get(11)?,
                        require_progress: req_prog != 0,
                        drain_by: r.get(13)?,
                        drain_reason: r.get(14)?,
                        holder_session: r.get(15)?,
                        server_now: now,
                    })
                })
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
        })
    }
}
