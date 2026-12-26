use crate::memory::lease_guard::sqlite_now_secs;
use crate::memory::lint::{detect_secret_pattern, validate_memory_key};
use crate::memory::query::row_to_record;
use crate::memory::schema::VALID_KINDS;
use crate::memory::store::MemoryStore;
use rusqlite::params;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct LintViolation {
    pub project: String,
    pub key: String,
    pub kind: String,
    pub issues: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct LintStats {
    pub active_checked: usize,
    pub archived_count: usize,
    pub empty_source: usize,
    pub oversized_content: usize,
    pub invalid_key: usize,
    pub invalid_kind: usize,
    pub checkpoint_no_ttl: usize,
    pub secret_detected: usize,
    pub max_content_bytes: usize,
    pub max_key_len: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct LintReport {
    pub ok: bool,
    pub project_filter: Option<String>,
    pub max_content_bytes: usize,
    pub stats: LintStats,
    pub violations: Vec<LintViolation>,
}

/// Audit seluruh entri memori aktif terhadap standar v1.0 (dipakai CLI `--lint-memory`).
pub fn lint_memories(
    store: &MemoryStore,
    project: Option<&str>,
    max_content_bytes: usize,
) -> Result<LintReport, String> {
    let proj = project
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    store.with_conn(|c| {
        let now = sqlite_now_secs(c)?;
        let archived_count: usize = c
            .query_row(
                "SELECT COUNT(*) FROM memories WHERE status = 'archived' AND (?1 IS NULL OR project = ?1)",
                params![proj],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let mut stmt = c
            .prepare(
                "SELECT project, key, kind, content, source, status, version, updated_by, updated_at, expires_at
                 FROM memories
                 WHERE status = 'active'
                   AND (expires_at IS NULL OR expires_at > ?1)
                   AND (?2 IS NULL OR project = ?2)
                 ORDER BY project, key",
            )
            .map_err(|e| format!("gagal prepare lint query: {e}"))?;
        let rows = stmt
            .query_map(params![now, proj], row_to_record)
            .map_err(|e| format!("gagal eksekusi lint query: {e}"))?;

        let mut stats = LintStats {
            archived_count,
            ..LintStats::default()
        };
        let mut violations = Vec::new();
        for row in rows {
            let rec = row.map_err(|e| e.to_string())?;
            stats.active_checked += 1;
            stats.max_content_bytes = stats.max_content_bytes.max(rec.content.len());
            stats.max_key_len = stats.max_key_len.max(rec.key.len());

            let mut issues = Vec::new();
            if let Err(e) = validate_memory_key(&rec.key) {
                stats.invalid_key += 1;
                issues.push(e);
            }
            if !VALID_KINDS.contains(&rec.kind.as_str()) {
                stats.invalid_kind += 1;
                issues.push(format!("kind '{}' tidak valid", rec.kind));
            }
            if rec.source.trim().is_empty() {
                stats.empty_source += 1;
                issues.push("source kosong".into());
            }
            if rec.content.trim().is_empty() || rec.content.len() > max_content_bytes {
                stats.oversized_content += 1;
                issues.push(format!(
                    "content {} byte (maks {max_content_bytes})",
                    rec.content.len()
                ));
            }
            if rec.kind == "checkpoint" && rec.expires_at.is_none() {
                stats.checkpoint_no_ttl += 1;
                issues.push("checkpoint tanpa expires_at/TTL".into());
            }
            if let Some(kind) = detect_secret_pattern(&rec.content)
                .or_else(|| detect_secret_pattern(&rec.source))
            {
                stats.secret_detected += 1;
                issues.push(format!("terdeteksi pola secret ({kind})"));
            }
            if !issues.is_empty() {
                violations.push(LintViolation {
                    project: rec.project,
                    key: rec.key,
                    kind: rec.kind,
                    issues,
                });
            }
        }
        Ok(LintReport {
            ok: violations.is_empty(),
            project_filter: proj,
            max_content_bytes,
            stats,
            violations,
        })
    })
}
