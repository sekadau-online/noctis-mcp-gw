use crate::memory::lease_guard::sqlite_now_secs;
use crate::memory::schema::{MemoryStats, ProjectSummary};
use rusqlite::{Connection, params};

/// Baca statistik ringkas jumlah entri aktif/arsip, claim aktif, & ringkasan per proyek.
pub fn read_stats(c: &Connection) -> Result<MemoryStats, String> {
    let now = sqlite_now_secs(c)?;
    let active: usize = c
        .query_row("SELECT COUNT(*) FROM memories WHERE status='active'", [], |r| {
            r.get(0)
        })
        .unwrap_or(0);
    let archived: usize = c
        .query_row(
            "SELECT COUNT(*) FROM memories WHERE status='archived'",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let active_claims: usize = c
        .query_row(
            "SELECT COUNT(*) FROM claims WHERE expires_at > ?1 AND (max_expires_at <= 0 OR max_expires_at > ?1)",
            params![now],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let mut stmt = c
        .prepare(
            "SELECT project, COUNT(*), MAX(updated_at)
             FROM memories WHERE status='active'
             GROUP BY project ORDER BY project",
        )
        .map_err(|e| e.to_string())?;
    let project_details: Vec<ProjectSummary> = stmt
        .query_map([], |r| {
            Ok(ProjectSummary {
                project: r.get(0)?,
                active: r.get(1)?,
                last_updated_at: r.get(2)?,
            })
        })
        .map_err(|e| e.to_string())?
        .flatten()
        .collect();
    let projects = project_details.iter().map(|d| d.project.clone()).collect();
    Ok(MemoryStats {
        active,
        archived,
        active_claims,
        projects,
        project_details,
    })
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
