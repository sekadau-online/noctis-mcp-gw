use crate::helpers::text_budget::truncate_utf8;
use crate::memory::claim_recovery::{
    DeadlockInfo, format_deadlock_error, format_own_claim_error, is_holder_session_dead,
};
use crate::memory::lease_guard::{
    ClaimAcquireOpts, bump_epoch_tx, mint_lease_token, sqlite_now_secs, suggested_backoff_ms,
};
use crate::memory::schema::ClaimRecord;
use crate::memory::store::{MemoryStore, clean_id};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{BTreeSet, HashMap};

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
        let holder_sid = truncate_utf8(opts.holder_session.trim(), 120);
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
                let req_set: BTreeSet<&str> = ordered.iter().map(String::as_str).collect();
                let non_reclaim_held: Vec<&(String, String)> = held
                    .iter()
                    .filter(|(p, r)| !(opts.reclaim_own && p == &proj && req_set.contains(r.as_str())))
                    .collect();

                // Anti-deadlock lintas proyek: larang akuisisi (project, resource) < tuple tertinggi milik agen.
                if let Some((max_p, max_r)) = non_reclaim_held.last()
                    && let Some(violator) = ordered
                        .iter()
                        .find(|r| (proj.as_str(), r.as_str()) < (max_p.as_str(), max_r.as_str()))
                {
                    let backoff = suggested_backoff_ms(&own, violator);
                    let extra = maybe_auto_release(c, &own, &held, opts.auto_release_on_conflict, &mut commit_release)?;
                    return Err(format_deadlock_error(&DeadlockInfo {
                        owner: &own, project: &proj, violator, max_p, max_r,
                        held: &held, requested: &ordered, backoff_ms: backoff, extra: &extra,
                    }));
                }

                let mut reclaimed_caps: HashMap<String, (i64, bool)> = HashMap::new();
                for res_id in &ordered {
                    let existing = read_existing_claim_tx(c, &proj, res_id)?;
                    if let Some((cur_owner, cur_purpose, cur_exp, cur_epoch, cur_state, cur_max_exp, cur_req_p, cur_sid)) = existing {
                        if is_holder_session_dead(&cur_sid) {
                            c.execute("DELETE FROM claims WHERE project = ?1 AND resource = ?2", params![proj, res_id])
                                .map_err(|e| format!("gagal bersihkan claim sesi mati: {e}"))?;
                            continue;
                        }
                        if cur_owner == own && opts.reclaim_own && cur_state != "draining" {
                            reclaimed_caps.insert(res_id.clone(), (cur_max_exp, cur_req_p != 0));
                            continue;
                        }
                        let rem = (cur_exp - now).max(1);
                        let backoff = suggested_backoff_ms(&own, res_id);
                        let extra = maybe_auto_release(c, &own, &held, opts.auto_release_on_conflict, &mut commit_release)?;
                        if cur_owner == own {
                            return Err(format_own_claim_error(&proj, res_id, &own, cur_epoch, &cur_state, rem, &extra));
                        }
                        return Err(format!(
                            "resource '{proj}/{res_id}' sedang di-claim oleh '{cur_owner}' (epoch {cur_epoch}, state={cur_state}, sisa {rem}s, tujuan: '{cur_purpose}'){extra}; retry_after_ms={backoff}"
                        ));
                    }
                }

                let mut records = Vec::with_capacity(ordered.len());
                for res_id in ordered {
                    let (eff_max_exp, eff_req_prog) = match reclaimed_caps.get(&res_id) {
                        Some(&(old_cap, old_req)) => {
                            let cap = if old_cap > 0 { old_cap.min(now + max_dur) } else { now + max_dur };
                            (cap, old_req || opts.require_progress)
                        }
                        None => (now + max_dur, opts.require_progress),
                    };
                    let exp = (now + ttl).min(eff_max_exp);
                    let epoch = bump_epoch_tx(c, &proj, &res_id)?;
                    let token = mint_lease_token(&proj, &res_id, &own, epoch);
                    c.execute(
                        "INSERT OR REPLACE INTO claims (project, resource, owner, purpose, acquired_at, expires_at,
                           lease_epoch, lease_token, state, max_expires_at, progress_step, progress_hash,
                           last_heartbeat_at, require_progress, drain_by, drain_reason, holder_session)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'active', ?9, ?10, ?11, ?5, ?12, '', '', ?13)",
                        params![
                            proj, res_id, own, purp, now, exp, epoch, token, eff_max_exp,
                            opts.progress_step, init_hash, i32::from(eff_req_prog), holder_sid
                        ],
                    )
                    .map_err(|e| format!("gagal simpan claim: {e}"))?;
                    records.push(ClaimRecord {
                        project: proj.clone(), resource: res_id, owner: own.clone(), purpose: purp.clone(),
                        acquired_at: now, expires_at: exp, remaining_secs: (exp - now).max(0),
                        lease_epoch: epoch, lease_token: token, state: "active".into(),
                        max_expires_at: eff_max_exp, hard_cap_remaining_secs: (eff_max_exp - now).max(0),
                        progress_step: opts.progress_step, progress_hash: init_hash.clone(),
                        last_heartbeat_at: now, require_progress: eff_req_prog,
                        drain_by: String::new(), drain_reason: String::new(),
                        holder_session: holder_sid.clone(), server_now: now,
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

type ExistingClaimRow = (String, String, i64, i64, String, i64, i32, String);

fn read_existing_claim_tx(c: &Connection, proj: &str, res_id: &str) -> Result<Option<ExistingClaimRow>, String> {
    c.query_row(
        "SELECT owner, purpose, expires_at, lease_epoch, state, max_expires_at, require_progress, holder_session
         FROM claims WHERE project = ?1 AND resource = ?2",
        params![proj, res_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)),
    )
    .optional()
    .map_err(|e| format!("gagal cek claim: {e}"))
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
