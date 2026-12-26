use crate::helpers::text_budget::truncate_utf8;
use crate::memory::lease_guard::{ClaimRenewOpts, LeaseGuard, sqlite_now_secs, verify_lease_tx};
use crate::memory::schema::ClaimRecord;
use crate::memory::store::{MemoryStore, clean_id};
use rusqlite::params;

/// Heartbeat berbasis bukti kemajuan kerja (`progress_step`/`progress_hash`) & hard cap `max_lease_duration`.
impl MemoryStore {
    pub fn claim_renew(
        &self,
        project: &str,
        resource: &str,
        owner: &str,
        opts: ClaimRenewOpts,
    ) -> Result<ClaimRecord, String> {
        let proj = clean_id(project, "project")?;
        let res_id = clean_id(resource, "resource")?;
        let own = clean_id(owner, "owner")?;
        let ttl = opts.ttl_secs.clamp(15, 3_600) as i64;

        self.with_conn(|c| {
            c.execute_batch("BEGIN IMMEDIATE")
                .map_err(|e| format!("gagal mulai transaksi renew: {e}"))?;
            let res = (|| {
                let now = sqlite_now_secs(c)?;
                let guard = LeaseGuard {
                    resource: res_id.clone(),
                    lease_token: opts.lease_token.clone(),
                    owner: own.clone(),
                };
                let epoch = verify_lease_tx(c, &proj, &guard, now)?;
                let (acquired_at, state, max_exp, cur_step, cur_hash, req_prog, cur_purp, d_by, d_reason, h_sid): (
                    i64, String, i64, i64, String, i32, String, String, String, String,
                ) = c
                    .query_row(
                        "SELECT acquired_at, state, max_expires_at, progress_step, progress_hash,
                                require_progress, purpose, drain_by, drain_reason, holder_session
                         FROM claims WHERE project = ?1 AND resource = ?2",
                        params![proj, res_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?)),
                    )
                    .map_err(|e| format!("gagal baca claim untuk renew: {e}"))?;

                if state == "draining" {
                    return Err(format!(
                        "409 CAS_CONFLICT: lease '{proj}/{res_id}' berstatus draining oleh '{d_by}' (alasan: '{d_reason}'); hentikan kerja & lepas claim"
                    ));
                }
                if max_exp > 0 && now >= max_exp {
                    return Err(format!(
                        "409 CAS_CONFLICT: batas keras max_lease_duration untuk '{proj}/{res_id}' sudah tercapai"
                    ));
                }

                let (next_step, next_hash) = validate_progress(
                    cur_step,
                    &cur_hash,
                    req_prog != 0,
                    opts.progress_step,
                    opts.progress_hash.as_deref(),
                )?;

                let effective_max = if max_exp > 0 { max_exp } else { now + ttl };
                let new_exp = (now + ttl).min(effective_max);
                let next_purp = opts
                    .purpose
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| truncate_utf8(s, 200))
                    .unwrap_or(cur_purp);
                c.execute(
                    "UPDATE claims SET expires_at = ?1, progress_step = ?2, progress_hash = ?3,
                                       last_heartbeat_at = ?4, purpose = ?5
                     WHERE project = ?6 AND resource = ?7",
                    params![new_exp, next_step, next_hash, now, next_purp, proj, res_id],
                )
                .map_err(|e| format!("gagal perbarui heartbeat claim: {e}"))?;

                Ok(ClaimRecord {
                    project: proj.clone(),
                    resource: res_id.clone(),
                    owner: own.clone(),
                    purpose: next_purp,
                    acquired_at,
                    expires_at: new_exp,
                    remaining_secs: (new_exp - now).max(0),
                    lease_epoch: epoch,
                    lease_token: opts.lease_token.trim().to_string(),
                    state,
                    max_expires_at: effective_max,
                    hard_cap_remaining_secs: (effective_max - now).max(0),
                    progress_step: next_step,
                    progress_hash: next_hash,
                    last_heartbeat_at: now,
                    require_progress: req_prog != 0,
                    drain_by: d_by,
                    drain_reason: d_reason,
                    holder_session: h_sid,
                    server_now: now,
                })
            })();
            match res {
                Ok(rec) => {
                    c.execute_batch("COMMIT").map_err(|e| format!("gagal commit renew: {e}"))?;
                    Ok(rec)
                }
                Err(e) => {
                    let _ = c.execute_batch("ROLLBACK");
                    Err(e)
                }
            }
        })
    }
}

fn validate_progress(
    cur_step: i64,
    cur_hash: &str,
    require_progress: bool,
    new_step: Option<i64>,
    new_hash: Option<&str>,
) -> Result<(i64, String), String> {
    let mut next_step = cur_step;
    let mut next_hash = cur_hash.to_string();
    let mut advanced = false;

    if let Some(step) = new_step {
        if step <= cur_step {
            return Err(format!(
                "heartbeat ditolak (zombie guard): progress_step ({step}) wajib naik dari sebelumnya ({cur_step})"
            ));
        }
        next_step = step;
        advanced = true;
    }
    if let Some(raw_h) = new_hash {
        let clean_h = truncate_utf8(raw_h.trim(), 128);
        if clean_h.is_empty() || clean_h == cur_hash {
            return Err("heartbeat ditolak (zombie guard): progress_hash wajib tidak kosong dan berubah dari sebelumnya".into());
        }
        next_hash = clean_h;
        advanced = true;
    }
    if (require_progress || cur_step > 0 || !cur_hash.is_empty()) && !advanced {
        return Err("heartbeat ditolak (zombie guard): sertakan progress_step naik atau progress_hash berubah".into());
    }
    Ok((next_step, next_hash))
}
