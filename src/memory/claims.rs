use crate::helpers::text_budget::truncate_utf8;
use crate::memory::claim_recovery::{
    DeadlockInfo, format_deadlock_error, format_own_claim_error, is_holder_session_dead,
};
use crate::memory::claim_tx::{
    InsertClaimInput, insert_claim_tx, list_owner_claims_all_projects_tx, maybe_auto_release,
    read_existing_claim_tx,
};
use crate::memory::lease_guard::{ClaimAcquireOpts, sqlite_now_secs, suggested_backoff_ms};
use crate::memory::schema::ClaimRecord;
use crate::memory::store::{MemoryStore, clean_id};
use rusqlite::params;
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
        let mut recs = self.claim_acquire_many(
            project,
            &[resource.to_string()],
            owner,
            purpose,
            opts,
        )?;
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
        let max_dur = opts
            .max_lease_duration_secs
            .max(ttl as u64)
            .clamp(ttl as u64, 14_400) as i64;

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
                    .filter(|(p, r)| {
                        !(opts.reclaim_own && p == &proj && req_set.contains(r.as_str()))
                    })
                    .collect();

                // Anti-deadlock lintas proyek: larang akuisisi (project, resource) < tuple tertinggi milik agen.
                if let Some((max_p, max_r)) = non_reclaim_held.last()
                    && let Some(violator) = ordered
                        .iter()
                        .find(|r| (proj.as_str(), r.as_str()) < (max_p.as_str(), max_r.as_str()))
                {
                    let backoff = suggested_backoff_ms(&own, violator);
                    let extra = maybe_auto_release(
                        c,
                        &own,
                        &held,
                        opts.auto_release_on_conflict,
                        &mut commit_release,
                    )?;
                    return Err(format_deadlock_error(&DeadlockInfo {
                        owner: &own,
                        project: &proj,
                        violator,
                        max_p,
                        max_r,
                        held: &held,
                        requested: &ordered,
                        backoff_ms: backoff,
                        extra: &extra,
                    }));
                }

                let mut reclaimed_caps: HashMap<String, (i64, bool)> = HashMap::new();
                for res_id in &ordered {
                    let existing = read_existing_claim_tx(c, &proj, res_id)?;
                    if let Some((
                        cur_owner,
                        cur_purpose,
                        cur_exp,
                        cur_epoch,
                        cur_state,
                        cur_max_exp,
                        cur_req_p,
                        cur_sid,
                    )) = existing
                    {
                        if is_holder_session_dead(&cur_sid) {
                            c.execute(
                                "DELETE FROM claims WHERE project = ?1 AND resource = ?2",
                                params![proj, res_id],
                            )
                            .map_err(|e| format!("gagal bersihkan claim sesi mati: {e}"))?;
                            continue;
                        }
                        if cur_owner == own && opts.reclaim_own && cur_state != "draining" {
                            reclaimed_caps.insert(res_id.clone(), (cur_max_exp, cur_req_p != 0));
                            continue;
                        }
                        let rem = (cur_exp - now).max(1);
                        let backoff = suggested_backoff_ms(&own, res_id);
                        let extra = maybe_auto_release(
                            c,
                            &own,
                            &held,
                            opts.auto_release_on_conflict,
                            &mut commit_release,
                        )?;
                        if cur_owner == own {
                            return Err(format_own_claim_error(
                                &proj,
                                res_id,
                                &own,
                                cur_epoch,
                                &cur_state,
                                rem,
                                &extra,
                            ));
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
                            let cap = if old_cap > 0 {
                                old_cap.min(now + max_dur)
                            } else {
                                now + max_dur
                            };
                            (cap, old_req || opts.require_progress)
                        }
                        None => (now + max_dur, opts.require_progress),
                    };
                    let rec = insert_claim_tx(
                        c,
                        InsertClaimInput {
                            project: &proj,
                            resource: res_id,
                            owner: &own,
                            purpose: &purp,
                            now,
                            ttl,
                            eff_max_exp,
                            eff_req_prog,
                            opts: &opts,
                            init_hash: &init_hash,
                            holder_sid: &holder_sid,
                        },
                    )?;
                    records.push(rec);
                }
                Ok(records)
            })();
            match outcome {
                Ok(recs) => {
                    c.execute_batch("COMMIT")
                        .map_err(|e| format!("gagal commit claim: {e}"))?;
                    Ok(recs)
                }
                Err(e) => {
                    let _ = if commit_release {
                        c.execute_batch("COMMIT")
                    } else {
                        c.execute_batch("ROLLBACK")
                    };
                    Err(e)
                }
            }
        })
    }
}
