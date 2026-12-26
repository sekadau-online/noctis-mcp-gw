use crate::helpers::text_budget::truncate_utf8;
use crate::memory::lease_guard::{
    BreakLeaseResult, bump_epoch_tx, current_epoch_tx, purge_expired_claims_tx, sqlite_now_secs,
};
use crate::memory::store::{MemoryStore, clean_id};
use rusqlite::{OptionalExtension, params};

/// Operasi preemption eksplisit (`drain` & admin override `break`) untuk melepas lock tanpa menunggu TTL habis.
impl MemoryStore {
    /// Tandai claim aktif sebagai `draining` agar agen berhenti memperpanjang & melepas lock dengan aman.
    pub fn claim_drain(
        &self,
        project: &str,
        resource: &str,
        actor: &str,
        reason: &str,
        grace_secs: u64,
    ) -> Result<BreakLeaseResult, String> {
        let proj = clean_id(project, "project")?;
        let res_id = clean_id(resource, "resource")?;
        let by = clean_id(actor, "actor")?;
        let rsn = truncate_utf8(reason.trim(), 200);
        let grace = grace_secs.clamp(5, 300) as i64;

        self.with_conn(|c| {
            c.execute_batch("BEGIN IMMEDIATE")
                .map_err(|e| format!("gagal mulai transaksi drain: {e}"))?;
            let out = (|| {
                let now = sqlite_now_secs(c)?;
                let _ = purge_expired_claims_tx(c, &proj, Some(&res_id), now)?;
                let cur_epoch = current_epoch_tx(c, &proj, &res_id)?;
                let cur: Option<(String, i64, i64)> = c
                    .query_row(
                        "SELECT owner, lease_epoch, expires_at FROM claims WHERE project = ?1 AND resource = ?2",
                        params![proj, res_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()
                    .map_err(|e| e.to_string())?;
                let Some((prev_owner, prev_epoch, cur_exp)) = cur else {
                    return Ok(BreakLeaseResult {
                        broken: false,
                        project: proj.clone(),
                        resource: res_id.clone(),
                        previous_owner: None,
                        previous_epoch: None,
                        new_epoch: cur_epoch,
                        state: "not_found".into(),
                    });
                };
                let new_exp = cur_exp.min(now + grace);
                c.execute(
                    "UPDATE claims SET state = 'draining', drain_by = ?1, drain_reason = ?2, expires_at = ?3
                     WHERE project = ?4 AND resource = ?5",
                    params![by, rsn, new_exp, proj, res_id],
                )
                .map_err(|e| format!("gagal set draining: {e}"))?;
                Ok(BreakLeaseResult {
                    broken: true,
                    project: proj.clone(),
                    resource: res_id.clone(),
                    previous_owner: Some(prev_owner),
                    previous_epoch: Some(prev_epoch),
                    new_epoch: prev_epoch,
                    state: "draining".into(),
                })
            })();
            match out {
                Ok(r) => {
                    c.execute_batch("COMMIT").map_err(|e| format!("gagal commit drain: {e}"))?;
                    Ok(r)
                }
                Err(e) => {
                    let _ = c.execute_batch("ROLLBACK");
                    Err(e)
                }
            }
        })
    }

    /// Putus paksa lease (admin override) & naikkan `lease_epoch` agar token pemilik lama langsung ditolak `409 CAS_CONFLICT`.
    pub fn claim_break(
        &self,
        project: &str,
        resource: &str,
        broken_by: &str,
        _reason: &str,
    ) -> Result<BreakLeaseResult, String> {
        let proj = clean_id(project, "project")?;
        let res_id = clean_id(resource, "resource")?;
        let _ = clean_id(broken_by, "broken_by")?;

        self.with_conn(|c| {
            c.execute_batch("BEGIN IMMEDIATE")
                .map_err(|e| format!("gagal mulai transaksi break-lease: {e}"))?;
            let out = (|| {
                let now = sqlite_now_secs(c)?;
                let _ = purge_expired_claims_tx(c, &proj, Some(&res_id), now)?;
                let cur: Option<(String, i64)> = c
                    .query_row(
                        "SELECT owner, lease_epoch FROM claims WHERE project = ?1 AND resource = ?2",
                        params![proj, res_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()
                    .map_err(|e| e.to_string())?;
                let n = c
                    .execute(
                        "DELETE FROM claims WHERE project = ?1 AND resource = ?2",
                        params![proj, res_id],
                    )
                    .map_err(|e| format!("gagal putus claim: {e}"))?;
                let new_epoch = if n > 0 {
                    bump_epoch_tx(c, &proj, &res_id)?
                } else {
                    current_epoch_tx(c, &proj, &res_id)?
                };
                Ok(BreakLeaseResult {
                    broken: n > 0,
                    project: proj.clone(),
                    resource: res_id.clone(),
                    previous_owner: cur.as_ref().map(|(o, _)| o.clone()),
                    previous_epoch: cur.map(|(_, ep)| ep),
                    new_epoch,
                    state: if n > 0 { "broken".into() } else { "not_found".into() },
                })
            })();
            match out {
                Ok(r) => {
                    c.execute_batch("COMMIT").map_err(|e| format!("gagal commit break-lease: {e}"))?;
                    Ok(r)
                }
                Err(e) => {
                    let _ = c.execute_batch("ROLLBACK");
                    Err(e)
                }
            }
        })
    }
}
