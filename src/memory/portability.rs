use crate::helpers::atomic_io::write_atomic;
use crate::memory::lease_guard::sqlite_now_secs;
use crate::memory::query::row_to_record;
use crate::memory::schema::{ExportBundle, normalize_kind};
use crate::memory::store::MemoryStore;
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportMode {
    Merge,
    Overwrite,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ImportReport {
    pub inserted: usize,
    pub updated: usize,
    pub skipped: usize,
}

/// Ekspor seluruh entri memori (atau 1 proyek) menjadi JSON portabel.
pub fn export_bundle_json(store: &MemoryStore, project: Option<&str>) -> Result<String, String> {
    let proj = project.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let (exported_at, records) = store.with_conn(|c| {
        let now = sqlite_now_secs(c)?;
        let mut stmt = c
            .prepare(
                "SELECT project, key, kind, content, source, status, version, updated_by, updated_at, expires_at
                 FROM memories
                 WHERE (?1 IS NULL OR project = ?1)
                 ORDER BY project, key",
            )
            .map_err(|e| format!("gagal prepare export: {e}"))?;
        let rows = stmt
            .query_map(params![proj], row_to_record)
            .map_err(|e| format!("gagal query export: {e}"))?;
        let list = rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
        Ok((now, list))
    })?;
    let bundle = ExportBundle {
        format_version: 1,
        exported_at,
        project_filter: proj,
        records,
    };
    serde_json::to_string_pretty(&bundle).map_err(|e| format!("gagal serialize export: {e}"))
}

/// Ekspor langsung ke berkas secara atomik (dipakai flag CLI `--export`).
pub fn export_to_file(store: &MemoryStore, project: Option<&str>, out_path: &Path) -> Result<usize, String> {
    let json = export_bundle_json(store, project)?;
    let bundle: ExportBundle = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    write_atomic(out_path, json.as_bytes())?;
    Ok(bundle.records.len())
}

/// Impor bundle JSON ke SQLite dalam 1 transaksi atomik (`Merge` mempertahankan versi lebih baru).
pub fn import_bundle_json(
    store: &MemoryStore,
    raw_json: &str,
    mode: ImportMode,
) -> Result<ImportReport, String> {
    let bundle: ExportBundle =
        serde_json::from_str(raw_json).map_err(|e| format!("format bundle import tidak valid: {e}"))?;
    let mut report = ImportReport::default();

    store.with_conn(|c| {
        c.execute_batch("BEGIN IMMEDIATE")
            .map_err(|e| format!("gagal mulai transaksi import: {e}"))?;
        let res = (|| {
            for rec in &bundle.records {
                let kind = normalize_kind(&rec.kind)?;
                let status = if rec.status == "archived" { "archived" } else { "active" };
                let existing: Option<(i64, i64)> = c
                    .query_row(
                        "SELECT updated_at, version FROM memories WHERE project = ?1 AND key = ?2",
                        params![rec.project, rec.key],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()
                    .map_err(|e| e.to_string())?;

                match existing {
                    None => {
                        c.execute(
                            "INSERT INTO memories (project, key, kind, content, source, status, version, updated_by, created_at, updated_at, expires_at)
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9, ?10)",
                            params![
                                rec.project, rec.key, kind, rec.content, rec.source, status,
                                rec.version.max(1), rec.updated_by, rec.updated_at, rec.expires_at
                            ],
                        )
                        .map_err(|e| format!("gagal insert import: {e}"))?;
                        report.inserted += 1;
                    }
                    Some((cur_ts, cur_ver)) => {
                        if mode == ImportMode::Merge && cur_ts >= rec.updated_at {
                            report.skipped += 1;
                            continue;
                        }
                        let next_ver = cur_ver.max(rec.version) + 1;
                        c.execute(
                            "UPDATE memories SET kind=?1, content=?2, source=?3, status=?4, version=?5, updated_by=?6, updated_at=?7, expires_at=?8
                             WHERE project=?9 AND key=?10",
                            params![
                                kind, rec.content, rec.source, status, next_ver,
                                rec.updated_by, rec.updated_at, rec.expires_at, rec.project, rec.key
                            ],
                        )
                        .map_err(|e| format!("gagal update import: {e}"))?;
                        report.updated += 1;
                    }
                }
            }
            Ok(())
        })();
        match res {
            Ok(()) => {
                c.execute_batch("COMMIT").map_err(|e| format!("gagal commit import: {e}"))?;
                Ok(report)
            }
            Err(e) => {
                let _ = c.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::schema::UpsertMemory;

    #[test]
    fn export_and_merge_import_roundtrip() {
        let p1 = std::env::temp_dir().join(format!("noctis_exp1_{}.db", std::process::id()));
        let p2 = std::env::temp_dir().join(format!("noctis_exp2_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&p1);
        let _ = std::fs::remove_file(&p2);
        let s1 = MemoryStore::new(p1.clone());
        let s2 = MemoryStore::new(p2.clone());

        s1.upsert(
            UpsertMemory {
                project: "demo".into(),
                key: "arch".into(),
                kind: "decision".into(),
                content: "Pakai Rust + SQLite".into(),
                source: "README".into(),
                updated_by: "agent-a".into(),
                expected_version: None,
                force: false,
                supersedes: Vec::new(),
                ttl_secs: None,
                lease_guard: None,
                require_lease: false,
            },
            2048,
        )
        .unwrap();

        let json = export_bundle_json(&s1, Some("demo")).unwrap();
        let r1 = import_bundle_json(&s2, &json, ImportMode::Merge).unwrap();
        assert_eq!((r1.inserted, r1.updated, r1.skipped), (1, 0, 0));
        let r2 = import_bundle_json(&s2, &json, ImportMode::Merge).unwrap();
        assert_eq!((r2.inserted, r2.updated, r2.skipped), (0, 0, 1));
        let _ = std::fs::remove_file(&p1);
        let _ = std::fs::remove_file(&p2);
    }
}
