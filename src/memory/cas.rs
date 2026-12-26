use crate::memory::lease_guard::{LeaseGuard, verify_lease_tx, verify_no_active_claim_tx};
use crate::memory::store::clean_id;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::BTreeSet;

/// Verifikasi strict CAS default di dalam transaksi `BEGIN IMMEDIATE`:
/// - Entri baru: boleh tanpa `expected_version` (atau `expected_version = 0`).
/// - Entri sudah ada (`active` maupun `archived`): wajib `expected_version` cocok atau `force = true`.
pub(crate) fn enforce_cas_tx(
    c: &Connection,
    project: &str,
    key: &str,
    expected_version: Option<i64>,
    force: bool,
) -> Result<i64, String> {
    let existing: Option<(i64, String, String)> = c
        .query_row(
            "SELECT version, updated_by, status FROM memories WHERE project = ?1 AND key = ?2",
            params![project, key],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(|e| format!("gagal cek versi memori: {e}"))?;

    match (&existing, expected_version) {
        (Some((cur, by, status)), Some(exp)) if *cur != exp => Err(format!(
            "409 CAS_CONFLICT: konflik versi memori '{project}/{key}' (status={status}): expected v{exp}, aktual v{cur} (diubah oleh '{by}')"
        )),
        (Some((cur, by, status)), None) if !force => Err(format!(
            "409 CAS_CONFLICT: memori '{project}/{key}' sudah ada (status={status}, v{cur}, terakhir oleh '{by}'); sertakan expected_version={cur} atau force=true"
        )),
        (None, Some(exp)) if exp != 0 => Err(format!(
            "409 CAS_CONFLICT: konflik versi memori '{project}/{key}': expected v{exp}, tetapi entri belum ada"
        )),
        (Some((cur, _, _)), _) => Ok(cur + 1),
        (None, _) => Ok(1),
    }
}

/// Arsipkan seluruh kunci pada daftar `supersedes` secara atomik dalam transaksi yang sama.
pub(crate) fn apply_supersedes_tx(
    c: &Connection,
    project: &str,
    current_key: &str,
    supersedes: &[String],
    updated_by: &str,
    now: i64,
) -> Result<Vec<String>, String> {
    if supersedes.is_empty() {
        return Ok(Vec::new());
    }
    let mut unique = BTreeSet::new();
    for raw in supersedes {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed == current_key {
            continue;
        }
        unique.insert(clean_id(trimmed, "supersedes")?);
    }
    let mut archived = Vec::new();
    for old_key in unique {
        let n = c
            .execute(
                "UPDATE memories
                 SET status = 'archived', version = version + 1, updated_by = ?1, updated_at = ?2
                 WHERE project = ?3 AND key = ?4 AND status = 'active'",
                params![updated_by, now, project, old_key],
            )
            .map_err(|e| format!("gagal supersede memori '{project}/{old_key}': {e}"))?;
        if n > 0 {
            archived.push(old_key);
        }
    }
    Ok(archived)
}

/// Pastikan mutasi memori menghormati fencing lease guard atau tidak bertabrakan dengan claim aktif.
pub(crate) fn enforce_mem_fence_tx(
    c: &Connection,
    project: &str,
    key: &str,
    lease_guard: Option<&LeaseGuard>,
    require_lease: bool,
    now: i64,
) -> Result<(), String> {
    if let Some(guard) = lease_guard {
        verify_lease_tx(c, project, guard, now).map(|_| ())
    } else if require_lease {
        Err(format!(
            "409 CAS_CONFLICT: mutasi memori '{project}/{key}' wajib membawa (resource, lease_token) aktif"
        ))
    } else {
        let mem_key = format!("mem:{key}");
        verify_no_active_claim_tx(c, project, &[key, &mem_key], now)
    }
}

#[cfg(test)]
mod tests {
    use crate::memory::schema::UpsertMemory;
    use crate::memory::store::MemoryStore;

    fn mk(key: &str, content: &str, by: &str, exp: Option<i64>, force: bool, sup: Vec<String>) -> UpsertMemory {
        UpsertMemory {
            project: "p1".into(), key: key.into(), kind: "decision".into(),
            content: content.into(), source: "docs/STANDARD.md".into(), updated_by: by.into(),
            expected_version: exp, force, supersedes: sup,
            ttl_secs: None, lease_guard: None, require_lease: false,
        }
    }

    #[test]
    fn strict_cas_blocks_implicit_overwrite_and_supports_force_archive_and_supersedes() {
        let p = std::env::temp_dir().join(format!("noctis_strict_cas_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&p);
        let store = MemoryStore::new(p.clone());

        // Baru: boleh tanpa expected_version
        let v1 = store.upsert(mk("k-old", "lama", "agy-main", None, false, vec![]), 2048).unwrap();
        assert_eq!(v1.version, 1);

        // Overwrite tanpa expected_version/force ditolak (bahkan oleh penulis sama)
        let err = store.upsert(mk("k-old", "timpa", "agy-main", None, false, vec![]), 2048).unwrap_err();
        assert!(err.contains("409 CAS_CONFLICT") && err.contains("expected_version=1"));

        // Overwrite dengan force=true diizinkan
        let v2 = store.upsert(mk("k-old", "revisi paksa", "hermes-main", None, true, vec![]), 2048).unwrap();
        assert_eq!(v2.version, 2);

        // Supersedes mengarsipkan k-old secara atomik saat menulis k-new
        let (k_new, sup) = store
            .upsert_detailed(mk("k-new", "baru", "agy-main", None, false, vec!["k-old".into()]), 2048)
            .unwrap();
        assert_eq!(k_new.version, 1);
        assert_eq!(sup, vec!["k-old".to_string()]);

        // Reaktivasi k-old (archived v3) tanpa expected_version/force wajib ditolak
        let reactivate_err = store.upsert(mk("k-old", "hidupkan", "agy-main", None, false, vec![]), 2048).unwrap_err();
        assert!(reactivate_err.contains("status=archived") && reactivate_err.contains("expected_version=3"));
        let reactivated = store.upsert(mk("k-old", "hidupkan sadar", "agy-main", Some(3), false, vec![]), 2048).unwrap();
        assert_eq!(reactivated.version, 4);

        let _ = std::fs::remove_file(&p);
    }
}
