use crate::memory::lease_guard::{ClaimAcquireOpts, bump_epoch_tx, mint_lease_token};
use crate::memory::schema::ClaimRecord;
use rusqlite::{Connection, OptionalExtension, params};

pub(crate) type ExistingClaimRow = (String, String, i64, i64, String, i64, i32, String);

pub(crate) struct InsertClaimInput<'a> {
    pub project: &'a str,
    pub resource: String,
    pub owner: &'a str,
    pub purpose: &'a str,
    pub now: i64,
    pub ttl: i64,
    pub eff_max_exp: i64,
    pub eff_req_prog: bool,
    pub opts: &'a ClaimAcquireOpts,
    pub init_hash: &'a str,
    pub holder_sid: &'a str,
}

pub(crate) fn insert_claim_tx(
    c: &Connection,
    inp: InsertClaimInput<'_>,
) -> Result<ClaimRecord, String> {
    let exp = (inp.now + inp.ttl).min(inp.eff_max_exp);
    let epoch = bump_epoch_tx(c, inp.project, &inp.resource)?;
    let token = mint_lease_token(inp.project, &inp.resource, inp.owner, epoch);
    c.execute(
        "INSERT OR REPLACE INTO claims (project, resource, owner, purpose, acquired_at, expires_at,
           lease_epoch, lease_token, state, max_expires_at, progress_step, progress_hash,
           last_heartbeat_at, require_progress, drain_by, drain_reason, holder_session)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'active', ?9, ?10, ?11, ?5, ?12, '', '', ?13)",
        params![
            inp.project,
            inp.resource,
            inp.owner,
            inp.purpose,
            inp.now,
            exp,
            epoch,
            token,
            inp.eff_max_exp,
            inp.opts.progress_step,
            inp.init_hash,
            i32::from(inp.eff_req_prog),
            inp.holder_sid
        ],
    )
    .map_err(|e| format!("gagal simpan claim: {e}"))?;

    Ok(ClaimRecord {
        project: inp.project.to_string(),
        resource: inp.resource,
        owner: inp.owner.to_string(),
        purpose: inp.purpose.to_string(),
        acquired_at: inp.now,
        expires_at: exp,
        remaining_secs: (exp - inp.now).max(0),
        lease_epoch: epoch,
        lease_token: token,
        state: "active".into(),
        max_expires_at: inp.eff_max_exp,
        hard_cap_remaining_secs: (inp.eff_max_exp - inp.now).max(0),
        progress_step: inp.opts.progress_step,
        progress_hash: inp.init_hash.to_string(),
        last_heartbeat_at: inp.now,
        require_progress: inp.eff_req_prog,
        drain_by: String::new(),
        drain_reason: String::new(),
        holder_session: inp.holder_sid.to_string(),
        server_now: inp.now,
    })
}

pub(crate) fn read_existing_claim_tx(
    c: &Connection,
    proj: &str,
    res_id: &str,
) -> Result<Option<ExistingClaimRow>, String> {
    c.query_row(
        "SELECT owner, purpose, expires_at, lease_epoch, state, max_expires_at, require_progress, holder_session
         FROM claims WHERE project = ?1 AND resource = ?2",
        params![proj, res_id],
        |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
            ))
        },
    )
    .optional()
    .map_err(|e| format!("gagal cek claim: {e}"))
}

pub(crate) fn list_owner_claims_all_projects_tx(
    c: &Connection,
    owner: &str,
) -> Result<Vec<(String, String)>, String> {
    let mut stmt = c
        .prepare(
            "SELECT project, resource FROM claims WHERE owner = ?1 ORDER BY project ASC, resource ASC",
        )
        .map_err(|e| format!("gagal baca claim milik agen: {e}"))?;
    let rows = stmt
        .query_map(params![owner], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

pub(crate) fn maybe_auto_release(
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
        c.execute(
            "DELETE FROM claims WHERE project = ?1 AND resource = ?2 AND owner = ?3",
            params![p, r, own],
        )
        .map_err(|e| format!("gagal auto-release claim saat konflik: {e}"))?;
        let _ = bump_epoch_tx(c, p, r)?;
        labels.push(format!("{p}/{r}"));
    }
    *commit_release = true;
    Ok(format!("; auto_released={labels:?}"))
}

#[cfg(test)]
mod tests {
    use crate::memory::store::MemoryStore;

    #[test]
    fn claim_blocks_second_agent_until_released() {
        let p = std::env::temp_dir().join(format!("noctis_claim_test_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&p);
        let store = MemoryStore::new(p.clone());

        let c1 = store
            .claim_acquire("proj", "src/chart.ts", "agent-a", "fix label", 120)
            .unwrap();
        assert_eq!((c1.owner.as_str(), c1.lease_epoch), ("agent-a", 1));
        assert!(
            store
                .claim_acquire("proj", "src/chart.ts", "agent-b", "refactor", 120)
                .is_err()
        );
        assert!(
            store
                .claim_release("proj", "src/chart.ts", "agent-b", false)
                .is_err()
        );
        assert!(
            store
                .claim_release("proj", "src/chart.ts", "agent-a", false)
                .unwrap()
        );
        let c2 = store
            .claim_acquire("proj", "src/chart.ts", "agent-b", "refactor", 120)
            .unwrap();
        assert_eq!(c2.lease_epoch, 2);
        let _ = std::fs::remove_file(&p);
    }
}
