use crate::monitor::metrics::OverviewPayload;
use std::collections::HashMap;

/// Parse query string HTTP (`?a=1&b=foo%20bar`) dengan percent-decoding aman.
pub fn parse_query_params(path: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some((_, qs)) = path.split_once('?') else {
        return out;
    };
    for pair in qs.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        out.insert(pct_decode(k), pct_decode(v));
    }
    out
}

/// Format metrik ke Prometheus exposition text (`GET /metrics`).
pub fn render_prometheus(o: &OverviewPayload) -> String {
    let mut s = String::new();
    s.push_str("# HELP noctis_tool_calls_total Total MCP tool calls recorded in audit window\n");
    s.push_str("# TYPE noctis_tool_calls_total counter\n");
    for t in &o.tools {
        let name = prom_escape(&t.tool);
        s.push_str(&format!(
            "noctis_tool_calls_total{{tool=\"{name}\",status=\"ok\"}} {}\n",
            t.ok
        ));
        s.push_str(&format!(
            "noctis_tool_calls_total{{tool=\"{name}\",status=\"err\"}} {}\n",
            t.err
        ));
    }
    s.push_str("# HELP noctis_tool_latency_p95_ms P95 latency in milliseconds per tool\n");
    s.push_str("# TYPE noctis_tool_latency_p95_ms gauge\n");
    for t in &o.tools {
        s.push_str(&format!(
            "noctis_tool_latency_p95_ms{{tool=\"{}\"}} {}\n",
            prom_escape(&t.tool),
            t.p95_ms
        ));
    }
    s.push_str(&format!("noctis_memories_active {}\n", o.active_memories));
    s.push_str(&format!("noctis_claims_active {}\n", o.active_claims));
    s.push_str(&format!(
        "noctis_response_bytes_total {}\n",
        o.total_response_bytes
    ));
    s.push_str(&format!(
        "noctis_truncated_calls_total {}\n",
        o.truncated_calls
    ));
    s.push_str(&format!(
        "noctis_browser_running {}\n",
        if o.browser_running { 1 } else { 0 }
    ));
    s.push_str(&format!(
        "noctis_browser_available_slots {}\n",
        o.available_page_slots
    ));
    s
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
