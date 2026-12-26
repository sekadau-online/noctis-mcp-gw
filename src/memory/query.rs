use crate::memory::lease_guard::sqlite_now_secs;
use crate::memory::schema::{MemoryRecord, MemoryStats, normalize_kind};
use rusqlite::{Connection, Row, params};

/// Pecah query bebas menjadi token aman untuk FTS5 (tahan `-`, `/`, `:`, tanda kutip).
pub fn tokenize_fts(raw: &str) -> Vec<String> {
    raw.split(|c: char| !c.is_alphanumeric() && c != '_')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .take(12)
        .map(|t| format!("\"{}\"*", t.replace('"', "")))
        .collect()
}

/// Bangun pasangan query FTS5: `(strict_and, fallback_or)` agar pencarian multi-kata presisi dulu.
pub fn build_fts_queries(raw: &str) -> Option<(String, Option<String>)> {
    let tokens = tokenize_fts(raw);
    if tokens.is_empty() {
        return None;
    }
    if tokens.len() == 1 {
        Some((tokens[0].clone(), None))
    } else {
        Some((tokens.join(" AND "), Some(tokens.join(" OR "))))
    }
}

/// Eksekusi pencarian FTS5 BM25 (coba `AND` dulu; fallback ke `OR` hanya bila 0 hasil).
pub fn recall_rows(
    c: &Connection,
    project: Option<&str>,
    kind: Option<&str>,
    query: Option<&str>,
    limit: usize,
) -> Result<Vec<MemoryRecord>, String> {
    let proj = project.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let knd = match kind.map(str::trim).filter(|s| !s.is_empty()) {
        Some(k) => Some(normalize_kind(k)?),
        None => None,
    };
    let lim = limit.clamp(1, 30) as i64;
    let now = sqlite_now_secs(c)?;

    if let Some((strict_q, fallback_q)) = query.and_then(build_fts_queries) {
        let primary = run_fts_query(c, &strict_q, proj.as_deref(), knd.as_deref(), now, lim)?;
        if !primary.is_empty() {
            return Ok(primary);
        }
        if let Some(fb) = fallback_q {
            return run_fts_query(c, &fb, proj.as_deref(), knd.as_deref(), now, lim);
        }
        Ok(primary)
    } else {
        let mut stmt = c
            .prepare(
                "SELECT project, key, kind, content, source, status, version, updated_by, updated_at, expires_at
                 FROM memories
                 WHERE status = 'active'
                   AND (expires_at IS NULL OR expires_at > ?1)
                   AND (?2 IS NULL OR project = ?2)
                   AND (?3 IS NULL OR kind = ?3)
                 ORDER BY updated_at DESC
                 LIMIT ?4",
            )
            .map_err(|e| format!("gagal prepare recall query: {e}"))?;
        let rows = stmt
            .query_map(params![now, proj, knd, lim], row_to_record)
            .map_err(|e| format!("gagal eksekusi recall query: {e}"))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }
}

fn run_fts_query(
    c: &Connection,
    fts_expr: &str,
    proj: Option<&str>,
    knd: Option<&str>,
    now: i64,
    lim: i64,
) -> Result<Vec<MemoryRecord>, String> {
    let mut stmt = c
        .prepare(
            "SELECT m.project, m.key, m.kind, m.content, m.source, m.status, m.version, m.updated_by, m.updated_at, m.expires_at
             FROM memories_fts f
             JOIN memories m ON m.id = f.rowid
             WHERE memories_fts MATCH ?1
               AND m.status = 'active'
               AND (m.expires_at IS NULL OR m.expires_at > ?2)
               AND (?3 IS NULL OR m.project = ?3)
               AND (?4 IS NULL OR m.kind = ?4)
             ORDER BY bm25(memories_fts), m.updated_at DESC
             LIMIT ?5",
        )
        .map_err(|e| format!("gagal prepare FTS query: {e}"))?;
    let rows = stmt
        .query_map(params![fts_expr, now, proj, knd, lim], row_to_record)
        .map_err(|e| format!("gagal eksekusi FTS query: {e}"))?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

/// Baca statistik ringkas jumlah entri aktif/arsip, claim aktif, & daftar proyek.
pub fn read_stats(c: &Connection) -> Result<MemoryStats, String> {
    let now = sqlite_now_secs(c)?;
    let active: usize = c
        .query_row("SELECT COUNT(*) FROM memories WHERE status='active'", [], |r| r.get(0))
        .unwrap_or(0);
    let archived: usize = c
        .query_row("SELECT COUNT(*) FROM memories WHERE status='archived'", [], |r| r.get(0))
        .unwrap_or(0);
    let active_claims: usize = c
        .query_row(
            "SELECT COUNT(*) FROM claims WHERE expires_at > ?1 AND (max_expires_at <= 0 OR max_expires_at > ?1)",
            params![now],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let mut stmt = c
        .prepare("SELECT DISTINCT project FROM memories WHERE status='active' ORDER BY project")
        .map_err(|e| e.to_string())?;
    let projects = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(|e| e.to_string())?
        .flatten()
        .collect();
    Ok(MemoryStats { active, archived, active_claims, projects })
}

/// Bersihkan memori & claim kadaluwarsa secara ringan tanpa `VACUUM` penuh (cocok untuk background task).
pub fn purge_expired_db(c: &Connection) -> Result<(usize, usize), String> {
    let now = sqlite_now_secs(c)?;
    let expired_mem = c
        .execute(
            "DELETE FROM memories WHERE expires_at IS NOT NULL AND expires_at <= ?1",
            params![now],
        )
        .map_err(|e| format!("gagal bersihkan memori kadaluwarsa: {e}"))?;
    let expired_claims = c
        .execute(
            "DELETE FROM claims WHERE expires_at <= ?1 OR (max_expires_at > 0 AND max_expires_at <= ?1)",
            params![now],
        )
        .map_err(|e| format!("gagal bersihkan claim kadaluwarsa: {e}"))?;
    let _ = c.execute_batch("PRAGMA optimize;");
    Ok((expired_mem, expired_claims))
}

/// Bersihkan memori & claim kadaluwarsa lalu padatkan berkas SQLite (`VACUUM`).
pub fn vacuum_db(c: &Connection) -> Result<(usize, usize), String> {
    let (expired_mem, expired_claims) = purge_expired_db(c)?;
    c.execute_batch("VACUUM;")
        .map_err(|e| format!("gagal vacuum SQLite: {e}"))?;
    Ok((expired_mem, expired_claims))
}

pub fn row_to_record(r: &Row<'_>) -> rusqlite::Result<MemoryRecord> {
    Ok(MemoryRecord {
        project: r.get(0)?,
        key: r.get(1)?,
        kind: r.get(2)?,
        content: r.get(3)?,
        source: r.get(4)?,
        status: r.get(5)?,
        version: r.get(6)?,
        updated_by: r.get(7)?,
        updated_at: r.get(8)?,
        expires_at: r.get(9)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_and_query_before_or_fallback() {
        let (strict, fb) = build_fts_queries("chart overlay-MA20").unwrap();
        assert_eq!(strict, "\"chart\"* AND \"overlay\"* AND \"MA20\"*");
        assert_eq!(fb.as_deref(), Some("\"chart\"* OR \"overlay\"* OR \"MA20\"*"));
    }
}
