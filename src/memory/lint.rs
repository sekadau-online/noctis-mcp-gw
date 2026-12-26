use crate::helpers::text_budget::truncate_utf8;
use crate::memory::lease_guard::sqlite_now_secs;
use crate::memory::query::row_to_record;
use crate::memory::schema::{MemoryRecord, VALID_KINDS};
use crate::memory::store::MemoryStore;
use rusqlite::params;
use serde::Serialize;

/// Panjang maksimum `key` memori sesuai standar v1.0 (`^[a-z0-9][a-z0-9._-]{0,47}$`).
pub const MAX_KEY_LEN: usize = 48;
/// Panjang maksimum field `source` (byte UTF-8).
pub const MAX_SOURCE_BYTES: usize = 240;
/// Ambang usia (hari) agar entri `checkpoint` ditandai `stale`.
pub const STALE_CHECKPOINT_DAYS: i64 = 7;
/// Ambang usia (hari) agar entri permanen (`fact`/`decision`/`bugfix`/`preference`) ditandai `stale`.
pub const STALE_PERMANENT_DAYS: i64 = 14;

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

/// Validasi format `key` memori v1.0: huruf kecil/angka, karakter `[a-z0-9._-]`, panjang `1..=48`.
pub fn validate_memory_key(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    if s.is_empty() || s.len() > MAX_KEY_LEN {
        return Err(format!(
            "key '{s}' melanggar standar v1.0: panjang wajib 1..={MAX_KEY_LEN} karakter (aktual {})",
            s.len()
        ));
    }
    let bytes = s.as_bytes();
    let first_ok = bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit();
    let rest_ok = bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.'));
    if !first_ok || !rest_ok {
        return Err(format!(
            "key '{s}' melanggar standar v1.0: wajib huruf kecil/angka diawali [a-z0-9] dan hanya [a-z0-9._-]"
        ));
    }
    Ok(s.to_string())
}

/// Deteksi pola secret/kredensial berisiko tinggi agar tidak pernah masuk ke DB memori.
pub fn detect_secret_pattern(text: &str) -> Option<&'static str> {
    if text.contains("-----BEGIN ") && text.contains("PRIVATE KEY-----") {
        return Some("PEM private key");
    }
    const PREFIXES: &[(&str, &str)] = &[
        ("ghp_", "GitHub PAT"), ("gho_", "GitHub OAuth token"), ("ghu_", "GitHub user token"),
        ("github_pat_", "GitHub fine-grained PAT"), ("sk-proj-", "OpenAI API key"),
        ("sk-live-", "Live secret API key"), ("sk-ant-", "Anthropic API key"),
        ("xoxb-", "Slack bot token"), ("xoxp-", "Slack user token"),
    ];
    if let Some((_, label)) = PREFIXES.iter().find(|(p, _)| text.contains(p)) {
        return Some(label);
    }
    if text.as_bytes().windows(20).any(|w| {
        w.starts_with(b"AKIA") && w[4..].iter().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    }) {
        return Some("AWS access key");
    }
    let lower = text.to_ascii_lowercase();
    if let Some(pos) = lower.find("authorization: bearer ") {
        let tok = text[pos + 22..].split_whitespace().next().unwrap_or("");
        if tok.len() >= 16 && !tok.starts_with('<') && !tok.contains("GANTI_") && !tok.contains("...") {
            return Some("Bearer authorization token");
        }
    }
    None
}

/// Validasi `source` memori v1.0: wajib non-kosong (path/commit/test/URL), dipotong rapi pada 240 byte.
pub fn validate_memory_source(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    if s.is_empty() {
        return Err("source memori wajib diisi (standar v1.0: sertakan path file, commit, hasil test, atau URL verifikasi)".into());
    }
    if let Some(kind) = detect_secret_pattern(s) {
        return Err(format!("source memori ditolak: terdeteksi pola secret ({kind})"));
    }
    Ok(truncate_utf8(s, MAX_SOURCE_BYTES))
}

/// Validasi `content` memori v1.0: non-kosong, bebas pola secret, dan ditolak bila melebihi `max_bytes`.
pub fn validate_memory_content(raw: &str, max_bytes: usize) -> Result<String, String> {
    let s = raw.trim();
    if s.is_empty() { return Err("content memori tidak boleh kosong".into()); }
    if s.len() > max_bytes {
        return Err(format!(
            "content memori terlalu besar: {} byte > maks {} byte (simpan detail di repo, tulis ringkasan + pointer di memori)",
            s.len(), max_bytes
        ));
    }
    if let Some(kind) = detect_secret_pattern(s) {
        return Err(format!("content memori ditolak: terdeteksi pola secret ({kind})"));
    }
    Ok(s.to_string())
}

/// Hitung `(stale, age_days)` dari `updated_at` / `expires_at` tanpa mengubah skema SQLite.
pub fn is_record_stale(rec: &MemoryRecord, now_secs: i64) -> (bool, i64) {
    let age_days = (now_secs - rec.updated_at).max(0) / 86_400;
    let expired = rec.expires_at.is_some_and(|exp| exp <= now_secs);
    let stale = if rec.kind == "checkpoint" {
        expired || age_days >= STALE_CHECKPOINT_DAYS
    } else {
        expired || age_days >= STALE_PERMANENT_DAYS
    };
    (stale, age_days)
}

/// Audit seluruh entri memori aktif terhadap standar v1.0 (dipakai CLI `--lint-memory`).
pub fn lint_memories(
    store: &MemoryStore,
    project: Option<&str>,
    max_content_bytes: usize,
) -> Result<LintReport, String> {
    let proj = project.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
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

        let mut stats = LintStats { archived_count, ..LintStats::default() };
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
                issues.push(format!("content {} byte (maks {max_content_bytes})", rec.content.len()));
            }
            if rec.kind == "checkpoint" && rec.expires_at.is_none() {
                stats.checkpoint_no_ttl += 1;
                issues.push("checkpoint tanpa expires_at/TTL".into());
            }
            if let Some(kind) = detect_secret_pattern(&rec.content).or_else(|| detect_secret_pattern(&rec.source)) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_v1_key_source_content_and_staleness() {
        assert!(validate_memory_key("auth-jwt-policy").is_ok());
        assert!(validate_memory_key("v1.0_setup-ok").is_ok());
        assert!(validate_memory_key("BadUpper").is_err());
        assert!(validate_memory_key("-leading-dash").is_err());
        assert!(validate_memory_key(&"a".repeat(49)).is_err());
        assert!(validate_memory_source("   ").is_err());
        assert!(validate_memory_source("docs/STANDARD.md").is_ok());
        assert!(validate_memory_content(&"x".repeat(2049), 2048).is_err());

        let old_cp = MemoryRecord {
            project: "p".into(), key: "cp".into(), kind: "checkpoint".into(),
            content: "x".into(), source: "s".into(), status: "active".into(),
            version: 1, updated_by: "agy".into(), updated_at: 0, expires_at: None,
        };
        assert_eq!(is_record_stale(&old_cp, 8 * 86_400), (true, 8));
        assert_eq!(is_record_stale(&old_cp, 2 * 86_400), (false, 2));
    }
}
