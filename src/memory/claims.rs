use crate::helpers::text_budget::truncate_utf8;
use crate::memory::lease_guard::{
    ClaimAcquireOpts, bump_epoch_tx, mint_lease_token, sqlite_now_secs, suggested_backoff_ms,
};
use crate::memory::schema::ClaimRecord;
use crate::memory::store::{MemoryStore, clean_id};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::BTreeSet;

/// Operasi akuisisi atomik (`BEGIN IMMEDIATE`) & anti-deadlock urutan leksikografis.
impl MemoryStore {
    pub fn claim_acquire(
        &self,
        project: &str,
        resource: &str,
        owner: &str,
        purpose: &str,
        ttl_secs: u64,
    ) -> Result<ClaimRecord, String> {
        let max_dur = ttl_secs.saturating_mul(4).clamp(ttl_secs.max(60), 1_800);
        self.claim_acquire_opts(
            project,
            resource,
            owner,
            purpose,
            ClaimAcquireOpts::with_defaults(ttl_secs, max_dur),
        )
    }

    pub fn claim_acquire_opts(
        &self,
        project: &str,
        resource: &str,
        owner: &str,
        purpose: &str,
        opts: ClaimAcquireOpts,
    ) -> Result<ClaimRecord, String> {
        let mut recs = self.claim_acquire_many(project, &[resource.to_string()], owner, purpose, opts)?;
        Ok(recs.remove(0))
    }

    /// Akuisisi atomik 1 atau beberapa resource dalam urutan leksikografis (`all-or-nothing`).
    pub fn claim_acquire_many(
        &self,
        project: &str,
        resources: &[String],
        owner: &str,
        purpose: &str,
        opts: ClaimAcquireOpts,
    ) -> Result<Vec<ClaimRecord>, String> {
        let proj = clean_id(project, "project")?;
        let own = clean_id(owner, "owner")?;
        if resources.is_empty() || resources.len() > 32 {
            return Err("daftar resources wajib berisi 1..=32 resource".into());
        }
        let mut sorted = BTreeSet::new();
        for r in resources {
            sorted.insert(clean_id(r, "resource")?);
        }
        let ordered: Vec<String> = sorted.into_iter().collect();
        let purp = truncate_utf8(purpose.trim(), 200);
        let init_hash = truncate_utf8(opts.progress_hash.trim(), 128);
        let ttl = opts.ttl_secs.clamp(15, 3_600) as i64;
        let max_dur = opts.max_lease_duration_secs.max(ttl as u64).clamp(ttl as u64, 14_400) as i64;

        self.with_conn(|c| {
            c.execute_batch("BEGIN IMMEDIATE")
                .map_err(|e| format!("gagal mulai transaksi claim: {e}"))?;
            let mut commit_release = false;
            let outcome = (|| {
                let now = sqlite_now_secs(c)?;
                let _ = c.execute(
                    "DELETE FROM claims WHERE expires_at <= ?1 OR (max_expires_at > 0 AND max_expires_at <= ?1)",
                    params![now],
                );
                let held = list_owner_claims_all_projects_tx(c, &own)?;

                // Anti-deadlock lintas proyek: larang akuisisi (project, resource) < tuple tertinggi milik agen.
                if let Some((max_p, max_r)) = held.last()
                    && let Some(violator) = ordered
                        .iter()
                        .find(|r| (proj.as_str(), r.as_str()) < (max_p.as_str(), max_r.as_str()))
                {
                    let backoff = suggested_backoff_ms(&own, violator);
                    let extra = maybe_auto_release(c, &own, &held, opts.auto_release_on_conflict, &mut commit_release)?;
                    return Err(format!(
                        "DEADLOCK_ORDER_VIOLATION: agen '{own}' sudah memegang '{max_p}/{max_r}' sehingga dilarang meminta '{proj}/{violator}' (wajib urutan leksikografis atau claim atomik via 'resources'){extra}; retry_after_ms={backoff}"
                    ));
                }

                for res_id in &ordered {
                    let existing: Option<(String, String, i64, i64, String)> = c
                        .query_row(
                            "SELECT owner, purpose, expires_at, lease_epoch, state FROM claims WHERE project = ?1 AND resource = ?2",
                            params![proj, res_id],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                        )
                        .optional()
                        .map_err(|e| format!("gagal cek claim: {e}"))?;
                    if let Some((cur_owner, cur_purpose, cur_exp, cur_epoch, cur_state)) = existing {
                        let rem = (cur_exp - now).max(1);
                        let backoff = suggested_backoff_ms(&own, res_id);
                        let extra = maybe_auto_release(c, &own, &held, opts.auto_release_on_conflict, &mut commit_release)?;
                        if cur_owner == own {
                            return Err(format!(
                                "resource '{proj}/{res_id}' sudah dipegang oleh '{own}' (epoch {cur_epoch}, state={cur_state}, sisa {rem}s); gunakan action='renew' dengan lease_token{extra}"
                            ));
                        }
                        return Err(format!(
                            "resource '{proj}/{res_id}' sedang di-claim oleh '{cur_owner}' (epoch {cur_epoch}, state={cur_state}, sisa {rem}s, tujuan: '{cur_purpose}'){extra}; retry_after_ms={backoff}"
                        ));
                    }
                }

                let exp = now + ttl;
                let max_exp = now + max_dur;
                let mut records = Vec::with_capacity(ordered.len());
                for res_id in ordered {
                    let epoch = bump_epoch_tx(c, &proj, &res_id)?;
                    let token = mint_lease_token(&proj, &res_id, &own, epoch);
                    c.execute(
                        "INSERT INTO claims (project, resource, owner, purpose, acquired_at, expires_at,
                           lease_epoch, lease_token, state, max_expires_at, progress_step, progress_hash,
                           last_heartbeat_at, require_progress, drain_by, drain_reason)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'active', ?9, ?10, ?11, ?5, ?12, '', '')",
                        params![
                            proj, res_id, own, purp, now, exp, epoch, token, max_exp,
                            opts.progress_step, init_hash, i32::from(opts.require_progress)
                        ],
                    )
                    .map_err(|e| format!("gagal simpan claim: {e}"))?;
                    records.push(ClaimRecord {
                        project: proj.clone(),
                        resource: res_id,
                        owner: own.clone(),
                        purpose: purp.clone(),
                        acquired_at: now,
                        expires_at: exp,
                        remaining_secs: ttl,
                        lease_epoch: epoch,
                        lease_token: token,
                        state: "active".into(),
                        max_expires_at: max_exp,
                        hard_cap_remaining_secs: max_dur,
                        progress_step: opts.progress_step,
                        progress_hash: init_hash.clone(),
                        last_heartbeat_at: now,
                        require_progress: opts.require_progress,
                        drain_by: String::new(),
                        drain_reason: String::new(),
                        server_now: now,
                    });
                }
                Ok(records)
            })();
            match outcome {
                Ok(recs) => {
                    c.execute_batch("COMMIT").map_err(|e| format!("gagal commit claim: {e}"))?;
                    Ok(recs)
                }
                Err(e) => {
                    let _ = if commit_release { c.execute_batch("COMMIT") } else { c.execute_batch("ROLLBACK") };
                    Err(e)
                }
            }
        })
    }
}

fn list_owner_claims_all_projects_tx(c: &Connection, owner: &str) -> Result<Vec<(String, String)>, String> {
    let mut stmt = c
        .prepare("SELECT project, resource FROM claims WHERE owner = ?1 ORDER BY project ASC, resource ASC")
        .map_err(|e| format!("gagal baca claim milik agen: {e}"))?;
    let rows = stmt
        .query_map(params![owner], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

fn maybe_auto_release(
    c: &Connection,
    own: &str,
    held: &[(String, String)],
    auto_release: bool,
    commit_release: &mut bool,
) -> Result<String, String> {
    if !auto_release || held.is_empty() {
        return Ok(String::new());
    }
    let mut labels = Vec::with_capacity(held.len());
    for (p, r) in held {
        c.execute("DELETE FROM claims WHERE project = ?1 AND resource = ?2 AND owner = ?3", params![p, r, own])
            .map_err(|e| format!("gagal auto-release claim saat konflik: {e}"))?;
        let _ = bump_epoch_tx(c, p, r)?;
        labels.push(format!("{p}/{r}"));
    }
    *commit_release = true;
    Ok(format!("; auto_released={labels:?}"))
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
        assert_eq!((c1.owner.as_str(), c1.lease_epoch), ("agent-a", 1));
        assert!(store.claim_acquire("proj", "src/chart.ts", "agent-b", "refactor", 120).is_err());
        assert!(store.claim_release("proj", "src/chart.ts", "agent-b", false).is_err());
        assert!(store.claim_release("proj", "src/chart.ts", "agent-a", false).unwrap());
        let c2 = store.claim_acquire("proj", "src/chart.ts", "agent-b", "refactor", 120).unwrap();
        assert_eq!(c2.lease_epoch, 2);
        let _ = std::fs::remove_file(&p);
    }
}
