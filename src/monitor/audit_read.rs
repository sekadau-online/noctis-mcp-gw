use crate::helpers::auth::MonitorCaller;
pub use crate::monitor::audit_parse::AuditEvent;
use crate::monitor::audit_parse::parse_lines;
pub use crate::monitor::prometheus::{parse_query_params, render_prometheus};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, Default)]
pub struct MonitorFilter {
    pub range_mins: u64,
    pub project: Option<String>,
    pub agent: Option<String>,
    pub tool: Option<String>,
    pub status: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileSig {
    pub len: u64,
    pub mtime_ns: u128,
}

struct CachedAudit {
    rot_sig: Option<FileSig>,
    cur_sig: Option<FileSig>,
    cur_offset: u64,
    events: Vec<AuditEvent>,
}

pub fn filter_from_params(params: &HashMap<String, String>) -> MonitorFilter {
    let opt = |k: &str| {
        params
            .get(k)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    MonitorFilter {
        range_mins: params
            .get("range_mins")
            .and_then(|s| s.parse().ok())
            .unwrap_or(1440),
        project: opt("project"),
        agent: opt("agent"),
        tool: opt("tool"),
        status: opt("status"),
    }
}

/// Fingerprint cepat `(rot_sig, cur_sig)` tanpa membaca isi berkas (untuk deteksi perubahan SSE).
pub fn audit_fingerprint(path: Option<&PathBuf>) -> (Option<FileSig>, Option<FileSig>) {
    let Some(base) = path else {
        return (None, None);
    };
    (file_sig(&rotated_path(base)), file_sig(base))
}

/// Baca event `audit.jsonl.1` + `audit.jsonl` dengan cache inkremental (hanya parse delta baru saat append).
pub fn read_audit_events(path: Option<&PathBuf>) -> Vec<AuditEvent> {
    let Some(base) = path else {
        return Vec::new();
    };
    let rot = rotated_path(base);
    let rot_sig = file_sig(&rot);
    let cur_sig = file_sig(base);

    static CACHE: OnceLock<Mutex<HashMap<PathBuf, CachedAudit>>> = OnceLock::new();
    let store = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let Ok(mut map) = store.lock() else {
        return full_read(&rot, base).0;
    };

    if let Some(entry) = map.get_mut(base) {
        if entry.rot_sig == rot_sig && entry.cur_sig == cur_sig {
            return entry.events.clone();
        }
        // Fast path append-only: file rotasi tetap & file aktif hanya bertambah ukurannya.
        if entry.rot_sig == rot_sig
            && let Some(cs) = cur_sig
            && cs.len >= entry.cur_offset
            && let Ok((added, new_off)) = read_delta(base, entry.cur_offset)
        {
            entry.events.extend(added);
            entry.cur_offset = new_off;
            entry.cur_sig = cur_sig;
            return entry.events.clone();
        }
    }

    let (events, cur_offset) = full_read(&rot, base);
    let out = events.clone();
    map.insert(
        base.clone(),
        CachedAudit {
            rot_sig,
            cur_sig,
            cur_offset,
            events,
        },
    );
    out
}

pub fn event_visible_to(e: &AuditEvent, caller: &MonitorCaller) -> bool {
    match e.project.as_deref() {
        Some(p) => caller.allows_project(p),
        None => caller.allows_all_projects(),
    }
}

fn rotated_path(base: &Path) -> PathBuf {
    let mut s = base.as_os_str().to_os_string();
    s.push(".1");
    PathBuf::from(s)
}

fn file_sig(p: &Path) -> Option<FileSig> {
    let meta = std::fs::metadata(p).ok()?;
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some(FileSig {
        len: meta.len(),
        mtime_ns,
    })
}

fn full_read(rot: &Path, cur: &Path) -> (Vec<AuditEvent>, u64) {
    let mut events = Vec::new();
    if let Ok(raw) = std::fs::read_to_string(rot) {
        parse_lines(&raw, &mut events);
    }
    let cur_offset = match read_delta(cur, 0) {
        Ok((evs, off)) => {
            events.extend(evs);
            off
        }
        Err(_) => 0,
    };
    events.sort_by_key(|e| e.ts_ms);
    (events, cur_offset)
}

fn read_delta(path: &Path, start_offset: u64) -> Result<(Vec<AuditEvent>, u64), std::io::Error> {
    let mut f = File::open(path)?;
    f.seek(SeekFrom::Start(start_offset))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    // Hanya konsumsi hingga newline terakhir agar baris yang masih sedang ditulis tidak terpotong.
    let valid_len = buf
        .iter()
        .rposition(|&b| b == b'\n')
        .map(|i| i + 1)
        .unwrap_or(0);
    let mut events = Vec::new();
    if valid_len > 0 {
        let text = String::from_utf8_lossy(&buf[..valid_len]);
        parse_lines(&text, &mut events);
    }
    Ok((events, start_offset + valid_len as u64))
}
