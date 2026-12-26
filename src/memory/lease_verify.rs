use crate::helpers::auth::ct_eq;
use crate::memory::lease_guard::{
    LeaseGuard, current_epoch_tx, parse_lease_token_epoch, purge_expired_claims_tx, sqlite_now_secs,
};
use crate::memory::store::{MemoryStore, clean_id};
use rusqlite::{Connection, OptionalExtension, params};

/// Verifikasi ketat `(resource, lease_token, owner)` terhadap epoch SQLite; tolak `409 CAS_CONFLICT` jika basi.
pub fn verify_lease_tx(
    c: &Connection,
    project: &str,
    guard: &LeaseGuard,
    now: i64,
) -> Result<i64, String> {
    let res = clean_id(&guard.resource, "resource")?;
    let own = clean_id(&guard.owner, "owner")?;
    let tok = guard.lease_token.trim();
    let Some(tok_epoch) = parse_lease_token_epoch(tok) else {
        return Err(format!(
            "409 CAS_CONFLICT: format lease_token tidak valid untuk '{project}/{res}'"
        ));
    };
    let _ = purge_expired_claims_tx(c, project, Some(&res), now)?;
    let cur_epoch = current_epoch_tx(c, project, &res)?;
    if tok_epoch < cur_epoch {
        return Err(format!(
            "409 CAS_CONFLICT: fencing token basi untuk '{project}/{res}' (token epoch {tok_epoch} < SQLite epoch {cur_epoch})"
        ));
    }
    let row: Option<(String, i64, String)> = c
        .query_row(
            "SELECT owner, lease_epoch, lease_token FROM claims WHERE project = ?1 AND resource = ?2",
            params![project, res],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(|e| format!("gagal verifikasi lease: {e}"))?;
    let Some((cur_owner, row_epoch, row_tok)) = row else {
        return Err(format!(
            "409 CAS_CONFLICT: lease '{project}/{res}' tidak aktif, kadaluwarsa, atau diputus (epoch SQLite: {cur_epoch})"
        ));
    };
    if cur_owner != own {
        return Err(format!(
            "409 CAS_CONFLICT: lease '{project}/{res}' milik '{cur_owner}', bukan '{own}'"
        ));
    }
    if row_epoch < cur_epoch || !ct_eq(row_tok.as_bytes(), tok.as_bytes()) {
        return Err(format!(
            "409 CAS_CONFLICT: lease_token tidak cocok atau epoch basi ({row_epoch} vs {cur_epoch})"
        ));
    }
    Ok(row_epoch)
}

/// Pastikan tidak ada claim aktif pada kandidat resource ketika penulis tidak menyertakan `lease_token`.
pub fn verify_no_active_claim_tx(
    c: &Connection,
    project: &str,
    candidates: &[&str],
    now: i64,
) -> Result<(), String> {
    for &cand in candidates {
        let trimmed = cand.trim();
        if trimmed.is_empty() {
            continue;
        }
        let _ = purge_expired_claims_tx(c, project, Some(trimmed), now)?;
        let active: Option<(String, i64)> = c
            .query_row(
                "SELECT owner, lease_epoch FROM claims WHERE project = ?1 AND resource = ?2",
                params![project, trimmed],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| format!("gagal cek claim aktif: {e}"))?;
        if let Some((owner, epoch)) = active {
            return Err(format!(
                "409 CAS_CONFLICT: resource '{project}/{trimmed}' di-claim aktif oleh '{owner}' (epoch {epoch}); wajib sertakan (resource, lease_token)"
            ));
        }
    }
    Ok(())
}

impl MemoryStore {
    /// Verifikasi fencing token untuk operasi tulis eksternal (`write_atomic_fenced`).
    pub fn verify_lease(&self, project: &str, guard: &LeaseGuard) -> Result<i64, String> {
        let proj = clean_id(project, "project")?;
        self.with_conn(|c| verify_lease_tx(c, &proj, guard, sqlite_now_secs(c)?))
    }

    /// Verifikasi penulis berkas: cek `lease_guard` bila ada, tolak bila `require_lease`, atau tolak bila ada claim aktif.
    pub fn verify_unclaimed_or_fenced(
        &self,
        project: &str,
        candidates: &[&str],
        guard: Option<&LeaseGuard>,
        require_lease: bool,
    ) -> Result<(), String> {
        let proj = clean_id(project, "project")?;
        self.with_conn(|c| {
            let now = sqlite_now_secs(c)?;
            if let Some(g) = guard {
                verify_lease_tx(c, &proj, g, now).map(|_| ())
            } else if require_lease {
                Err(format!(
                    "409 CAS_CONFLICT: policy require_lease_for_writes aktif; sertakan (resource, lease_token) untuk '{proj}'"
                ))
            } else {
                verify_no_active_claim_tx(c, &proj, candidates, now)
            }
        })
    }
}
