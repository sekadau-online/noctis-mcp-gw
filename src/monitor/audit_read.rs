use crate::helpers::auth::MonitorCaller;
use crate::monitor::metrics::OverviewPayload;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, Serialize)]
pub struct AuditEvent {
    pub ts_ms: u64,
    pub tool: String,
    pub agent: String,
    pub project: Option<String>,
    pub ok: bool,
    pub duration_ms: u64,
    pub response_bytes: usize,
    pub truncated: bool,
    pub summary: String,
    pub args: Value,
}

#[derive(Debug, Default)]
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

/// Parse query string HTTP (`?a=1&b=foo%20bar`) dengan percent-decoding aman.
pub fn parse_query_params(path: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some((_, qs)) = path.split_once('?') else { return out };
    for pair in qs.split('&') {
        if pair.is_empty() { continue; }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        out.insert(pct_decode(k), pct_decode(v));
    }
    out
}

pub fn filter_from_params(params: &HashMap<String, String>) -> MonitorFilter {
    let opt = |k: &str| params.get(k).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    MonitorFilter {
        range_mins: params.get("range_mins").and_then(|s| s.parse().ok()).unwrap_or(1440),
        project: opt("project"),
        agent: opt("agent"),
        tool: opt("tool"),
        status: opt("status"),
    }
}

/// Fingerprint cepat `(rot_sig, cur_sig)` tanpa membaca isi berkas (untuk deteksi perubahan SSE).
pub fn audit_fingerprint(path: Option<&PathBuf>) -> (Option<FileSig>, Option<FileSig>) {
    let Some(base) = path else { return (None, None) };
    (file_sig(&rotated_path(base)), file_sig(base))
}

/// Baca event `audit.jsonl.1` + `audit.jsonl` dengan cache inkremental (hanya parse delta baru saat append).
pub fn read_audit_events(path: Option<&PathBuf>) -> Vec<AuditEvent> {
    let Some(base) = path else { return Vec::new() };
    let rot = rotated_path(base);
    let rot_sig = file_sig(&rot);
    let cur_sig = file_sig(base);

    static CACHE: OnceLock<Mutex<HashMap<PathBuf, CachedAudit>>> = OnceLock::new();
    let store = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let Ok(mut map) = store.lock() else { return full_read(&rot, base).0 };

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
    map.insert(base.clone(), CachedAudit { rot_sig, cur_sig, cur_offset, events });
    out
}

pub fn event_visible_to(e: &AuditEvent, caller: &MonitorCaller) -> bool {
    match e.project.as_deref() {
        Some(p) => caller.allows_project(p),
        None => caller.allows_all_projects(),
    }
}

/// Format metrik ke Prometheus exposition text (`GET /metrics`).
pub fn render_prometheus(o: &OverviewPayload) -> String {
    let mut s = String::new();
    s.push_str("# HELP noctis_tool_calls_total Total MCP tool calls recorded in audit window\n");
    s.push_str("# TYPE noctis_tool_calls_total counter\n");
    for t in &o.tools {
        let name = prom_escape(&t.tool);
        s.push_str(&format!("noctis_tool_calls_total{{tool=\"{name}\",status=\"ok\"}} {}\n", t.ok));
        s.push_str(&format!("noctis_tool_calls_total{{tool=\"{name}\",status=\"err\"}} {}\n", t.err));
    }
    s.push_str("# HELP noctis_tool_latency_p95_ms P95 latency in milliseconds per tool\n");
    s.push_str("# TYPE noctis_tool_latency_p95_ms gauge\n");
    for t in &o.tools {
        s.push_str(&format!("noctis_tool_latency_p95_ms{{tool=\"{}\"}} {}\n", prom_escape(&t.tool), t.p95_ms));
    }
    s.push_str(&format!("noctis_memories_active {}\n", o.active_memories));
    s.push_str(&format!("noctis_claims_active {}\n", o.active_claims));
    s.push_str(&format!("noctis_response_bytes_total {}\n", o.total_response_bytes));
    s.push_str(&format!("noctis_truncated_calls_total {}\n", o.truncated_calls));
    s.push_str(&format!("noctis_browser_running {}\n", if o.browser_running { 1 } else { 0 }));
    s.push_str(&format!("noctis_browser_available_slots {}\n", o.available_page_slots));
    s
}

fn rotated_path(base: &Path) -> PathBuf {
    let mut s = base.as_os_str().to_os_string();
    s.push(".1");
    PathBuf::from(s)
}

fn file_sig(p: &Path) -> Option<FileSig> {
    let meta = std::fs::metadata(p).ok()?;
    let mtime_ns = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0);
    Some(FileSig { len: meta.len(), mtime_ns })
}

fn full_read(rot: &Path, cur: &Path) -> (Vec<AuditEvent>, u64) {
    let mut events = Vec::new();
    if let Ok(raw) = std::fs::read_to_string(rot) {
        parse_lines(&raw, &mut events);
    }
    let cur_offset = match read_delta(cur, 0) {
        Ok((evs, off)) => { events.extend(evs); off }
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
    let valid_len = buf.iter().rposition(|&b| b == b'\n').map(|i| i + 1).unwrap_or(0);
    let mut events = Vec::new();
    if valid_len > 0 {
        let text = String::from_utf8_lossy(&buf[..valid_len]);
        parse_lines(&text, &mut events);
    }
    Ok((events, start_offset + valid_len as u64))
}

fn parse_lines(raw: &str, out: &mut Vec<AuditEvent>) {
    for line in raw.lines() {
        if let Ok(v) = serde_json::from_str::<Value>(line)
            && let Some(ev) = parse_audit_line(&v)
        {
            out.push(ev);
        }
    }
}

fn parse_audit_line(v: &Value) -> Option<AuditEvent> {
    let ts_ms = v.get("ts_ms")?.as_u64()?;
    let tool = v.get("tool")?.as_str()?.to_string();
    let ok = v.get("ok").and_then(Value::as_bool).unwrap_or(false);
    let duration_ms = v.get("duration_ms").and_then(Value::as_u64).unwrap_or(0);
    let response_bytes = v.get("response_bytes").and_then(Value::as_u64).unwrap_or(0) as usize;
    let truncated = v.get("truncated").and_then(Value::as_bool).unwrap_or(false);
    let summary = v.get("summary").and_then(Value::as_str).unwrap_or("").to_string();
    let args = v.get("args").cloned().unwrap_or(Value::Null);
    let agent = v.get("agent").and_then(Value::as_str).map(str::to_string)
        .or_else(|| parse_bracket_agent(&summary))
        .unwrap_or_else(|| "system".into());
    let project = v.get("project").and_then(Value::as_str)
        .or_else(|| args.get("project").and_then(Value::as_str))
        .map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    Some(AuditEvent { ts_ms, tool, agent, project, ok, duration_ms, response_bytes, truncated, summary, args })
}

fn parse_bracket_agent(summary: &str) -> Option<String> {
    let rest = summary.strip_prefix('[')?;
    let name = rest[..rest.find(']')?].trim();
    if name.is_empty() || name.len() > 64 { None } else { Some(name.to_string()) }
}

fn prom_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn pct_decode(s: &str) -> String {
    let bytes = s.replace('+', " ").into_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
