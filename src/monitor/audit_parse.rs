use serde::Serialize;
use serde_json::Value;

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

/// Parse teks JSONL audit baris demi baris ke dalam vektor `AuditEvent`.
pub(crate) fn parse_lines(raw: &str, out: &mut Vec<AuditEvent>) {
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
    let summary = v
        .get("summary")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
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
    let name = rest[..rest.find(']')?].trim();
    if name.is_empty() || name.len() > 64 {
        None
    } else {
        Some(name.to_string())
    }
}
