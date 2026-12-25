use crate::helpers::auth::MonitorCaller;
use crate::monitor::metrics::OverviewPayload;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;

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

/// Baca seluruh event dari `audit.jsonl.1` + `audit.jsonl` (kompatibel format lama & baru).
pub fn read_audit_events(path: Option<&PathBuf>) -> Vec<AuditEvent> {
    let Some(base) = path else { return Vec::new() };
    let mut rotated = base.as_os_str().to_os_string();
    rotated.push(".1");
    let mut events = Vec::new();
    for fp in [PathBuf::from(rotated), base.clone()] {
        let Ok(raw) = std::fs::read_to_string(&fp) else { continue };
        for line in raw.lines() {
            if let Ok(v) = serde_json::from_str::<Value>(line)
                && let Some(ev) = parse_audit_line(&v)
            {
                events.push(ev);
            }
        }
    }
    events.sort_by_key(|e| e.ts_ms);
    events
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

fn parse_audit_line(v: &Value) -> Option<AuditEvent> {
    let ts_ms = v.get("ts_ms")?.as_u64()?;
    let tool = v.get("tool")?.as_str()?.to_string();
    let ok = v.get("ok").and_then(Value::as_bool).unwrap_or(false);
    let duration_ms = v.get("duration_ms").and_then(Value::as_u64).unwrap_or(0);
    let response_bytes = v.get("response_bytes").and_then(Value::as_u64).unwrap_or(0) as usize;
    let truncated = v.get("truncated").and_then(Value::as_bool).unwrap_or(false);
    let summary = v.get("summary").and_then(Value::as_str).unwrap_or("").to_string();
    let args = v.get("args").cloned().unwrap_or(Value::Null);
    let agent = v
        .get("agent")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| parse_bracket_agent(&summary))
        .unwrap_or_else(|| "system".into());
    let project = v
        .get("project")
        .and_then(Value::as_str)
        .or_else(|| args.get("project").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Some(AuditEvent {
        ts_ms,
        tool,
        agent,
        project,
        ok,
        duration_ms,
        response_bytes,
        truncated,
        summary,
        args,
    })
}

fn parse_bracket_agent(summary: &str) -> Option<String> {
    let rest = summary.strip_prefix('[')?;
    let end = rest.find(']')?;
    let name = rest[..end].trim();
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
