use crate::helpers::auth::{ct_eq, sha256_hex};
use crate::memory::store::{MemoryStore, clean_id};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

static TOKEN_SEQ: AtomicU64 = AtomicU64::new(1);

/// Bukti kepemilikan lease aktif yang wajib diverifikasi di sisi penulis (`mem_write` / `write_atomic`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LeaseGuard {
    pub resource: String,
    pub lease_token: String,
    pub owner: String,
}

/// Opsi lanjutan saat mengakuisisi satu atau beberapa claim secara atomik.
#[derive(Debug, Clone)]
pub struct ClaimAcquireOpts {
    pub ttl_secs: u64,
    pub max_lease_duration_secs: u64,
    pub require_progress: bool,
    pub progress_step: i64,
    pub progress_hash: String,
    pub auto_release_on_conflict: bool,
    pub reclaim_own: bool,
    pub holder_session: String,
}

impl ClaimAcquireOpts {
    pub fn with_defaults(ttl_secs: u64, max_lease_duration_secs: u64) -> Self {
        Self {
            ttl_secs,
            max_lease_duration_secs,
            require_progress: false,
            progress_step: 0,
            progress_hash: String::new(),
            auto_release_on_conflict: false,
            reclaim_own: false,
            holder_session: String::new(),
        }
    }
}

/// Opsi heartbeat/perpanjangan berbasis progres & batas keras (`max_lease_duration`).
#[derive(Debug, Clone)]
pub struct ClaimRenewOpts {
    pub lease_token: String,
    pub ttl_secs: u64,
    pub progress_step: Option<i64>,
    pub progress_hash: Option<String>,
    pub purpose: Option<String>,
}

/// Hasil operasi preemption (`drain` / `break`) untuk audit trail yang terstruktur.
#[derive(Debug, Clone, Serialize)]
pub struct BreakLeaseResult {
    pub broken: bool,
    pub project: String,
    pub resource: String,
    pub previous_owner: Option<String>,
    pub previous_epoch: Option<i64>,
    pub new_epoch: i64,
    pub state: String,
}

/// Sumber waktu terpusat SQLite (`strftime('%s','now')`) dengan *monotonic floor* agar kebal NTP backward jump.
pub fn sqlite_now_secs(c: &Connection) -> Result<i64, String> {
    let raw: i64 = c
        .query_row("SELECT CAST(strftime('%s', 'now') AS INTEGER)", [], |r| r.get(0))
        .map_err(|e| format!("gagal baca jam terpusat SQLite: {e}"))?;
    static ANCHOR: OnceLock<Mutex<(i64, Instant)>> = OnceLock::new();
    let lock = ANCHOR.get_or_init(|| Mutex::new((raw, Instant::now())));
    let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
    let mono_est = g.0 + g.1.elapsed().as_secs() as i64;
    let effective = raw.max(mono_est);
    if raw > mono_est {
        *g = (raw, Instant::now());
    }
    Ok(effective)
}

/// Terbitkan `lease_token` terikat ke `(project, resource, owner, epoch)` & nonce unik.
pub fn mint_lease_token(project: &str, resource: &str, owner: &str, epoch: i64) -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let seq = TOKEN_SEQ.fetch_add(1, Ordering::Relaxed);
    let digest = sha256_hex(&format!("{project}:{resource}:{owner}:{epoch}:{}:{nanos}:{seq}", std::process::id()));
    format!("lt-{epoch}-{}", &digest[..16])
}

/// Ekstrak `lease_epoch` monotonic dari `lease_token` berformat `lt-<epoch>-<hex>`.
pub fn parse_lease_token_epoch(token: &str) -> Option<i64> {
    let (epoch_s, hex_s) = token.trim().strip_prefix("lt-")?.split_once('-')?;
    if hex_s.len() < 16 || !hex_s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let epoch: i64 = epoch_s.parse().ok()?;
    (epoch > 0).then_some(epoch)
}

/// Ambil `last_epoch` monotonic saat ini dari `claim_epochs` (0 bila belum pernah terbit).
pub fn current_epoch_tx(c: &Connection, project: &str, resource: &str) -> Result<i64, String> {
    c.query_row(
        "SELECT last_epoch FROM claim_epochs WHERE project = ?1 AND resource = ?2",
        params![project, resource],
        |r| r.get(0),
    )
    .optional()
    .map_err(|e| format!("gagal baca lease_epoch: {e}"))
    .map(|v| v.unwrap_or(0))
}

/// Naikkan `lease_epoch` secara monotonic di dalam transaksi aktif & kembalikan nilai baru.
pub fn bump_epoch_tx(c: &Connection, project: &str, resource: &str) -> Result<i64, String> {
    c.execute(
        "INSERT INTO claim_epochs (project, resource, last_epoch) VALUES (?1, ?2, 1)
         ON CONFLICT(project, resource) DO UPDATE SET last_epoch = last_epoch + 1",
        params![project, resource],
    )
    .map_err(|e| format!("gagal naikkan lease_epoch: {e}"))?;
    current_epoch_tx(c, project, resource)
}

/// Hapus claim yang sudah melewati `expires_at` atau batas keras `max_expires_at`.
pub fn purge_expired_claims_tx(
    c: &Connection,
    project: &str,
    resource: Option<&str>,
    now: i64,
) -> Result<usize, String> {
    match resource {
        Some(res) => c.execute(
            "DELETE FROM claims WHERE project = ?1 AND resource = ?2
             AND (expires_at <= ?3 OR (max_expires_at > 0 AND max_expires_at <= ?3))",
            params![project, res, now],
        ),
        None => c.execute(
            "DELETE FROM claims WHERE project = ?1
             AND (expires_at <= ?2 OR (max_expires_at > 0 AND max_expires_at <= ?2))",
            params![project, now],
        ),
    }
    .map_err(|e| format!("gagal bersihkan claim expired: {e}"))
}

/// Verifikasi ketat `(resource, lease_token, owner)` terhadap epoch SQLite; tolak `409 CAS_CONFLICT` jika basi.
pub fn verify_lease_tx(c: &Connection, project: &str, guard: &LeaseGuard, now: i64) -> Result<i64, String> {
    let res = clean_id(&guard.resource, "resource")?;
    let own = clean_id(&guard.owner, "owner")?;
    let tok = guard.lease_token.trim();
    let Some(tok_epoch) = parse_lease_token_epoch(tok) else {
        return Err(format!("409 CAS_CONFLICT: format lease_token tidak valid untuk '{project}/{res}'"));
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
        return Err(format!("409 CAS_CONFLICT: lease '{project}/{res}' milik '{cur_owner}', bukan '{own}'"));
    }
    if row_epoch < cur_epoch || !ct_eq(row_tok.as_bytes(), tok.as_bytes()) {
        return Err(format!("409 CAS_CONFLICT: lease_token tidak cocok atau epoch basi ({row_epoch} vs {cur_epoch})"));
    }
    Ok(row_epoch)
}

/// Pastikan tidak ada claim aktif pada kandidat resource ketika penulis tidak menyertakan `lease_token`.
pub fn verify_no_active_claim_tx(c: &Connection, project: &str, candidates: &[&str], now: i64) -> Result<(), String> {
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

/// Saran backoff jittered (150..=650 ms) saat konflik lock agar agen tidak retry serentak.
pub fn suggested_backoff_ms(owner: &str, resource: &str) -> u64 {
    let seq = TOKEN_SEQ.fetch_add(1, Ordering::Relaxed);
    let h = sha256_hex(&format!("{owner}:{resource}:{seq}"));
    150 + (u64::from_str_radix(&h[..4], 16).unwrap_or(0) % 501)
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
