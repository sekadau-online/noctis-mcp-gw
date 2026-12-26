use crate::helpers::auth::sha256_hex;
use crate::helpers::setup::set_file_private;
use serde::Serialize;
use serde_json::Value;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

/// Nilai `prev_hash` untuk entri pertama pada rantai audit tamper-evident.
pub const GENESIS_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

#[derive(Serialize)]
struct AuditEntry<'a> {
    ts_ms: u128,
    tool: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<&'a str>,
    ok: bool,
    duration_ms: u128,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_bytes: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    truncated: Option<bool>,
    summary: &'a str,
    args: Value,
    prev_hash: &'a str,
}

/// Audit logger JSONL tamper-evident (hash-chain SHA-256) dengan redaksi otomatis & rotasi aman.
#[derive(Clone, Debug)]
pub struct AuditLogger {
    path: Option<PathBuf>,
    max_bytes: u64,
    write_lock: Arc<Mutex<Option<String>>>,
}

impl AuditLogger {
    pub fn new(path: Option<PathBuf>, max_bytes: u64) -> Self {
        Self {
            path,
            max_bytes: max_bytes.max(1024),
            write_lock: Arc::new(Mutex::new(None)),
        }
    }

    pub fn path(&self) -> Option<&PathBuf> {
        self.path.as_ref()
    }

    pub fn record(&self, tool: &str, args: &Value, ok: bool, duration_ms: u128, summary: &str) {
        self.record_full(tool, None, None, args, ok, duration_ms, None, None, summary);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_ctx(
        &self,
        tool: &str,
        agent: Option<&str>,
        project: Option<&str>,
        args: &Value,
        ok: bool,
        duration_ms: u128,
        summary: &str,
    ) {
        self.record_full(tool, agent, project, args, ok, duration_ms, None, None, summary);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_full(
        &self,
        tool: &str,
        agent: Option<&str>,
        project: Option<&str>,
        args: &Value,
        ok: bool,
        duration_ms: u128,
        response_bytes: Option<usize>,
        truncated: Option<bool>,
        summary: &str,
    ) {
        let Some(ref path) = self.path else {
            return;
        };
        let ts_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let redacted = redact_value(args);

        let mut last_hash = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        let rotated = rotated_audit_path(path);
        if !path.exists() && !rotated.exists() {
            *last_hash = None;
        }
        let prev_hash = last_hash
            .clone()
            .unwrap_or_else(|| read_tail_hash(path, &rotated).unwrap_or_else(|| GENESIS_HASH.into()));

        let entry = AuditEntry {
            ts_ms,
            tool,
            agent: agent.map(str::trim).filter(|s| !s.is_empty()),
            project: project.map(str::trim).filter(|s| !s.is_empty()),
            ok,
            duration_ms,
            response_bytes,
            truncated,
            summary,
            args: redacted,
            prev_hash: &prev_hash,
        };
        let Ok(body_json) = serde_json::to_string(&entry) else {
            return;
        };
        let Some(prefix) = body_json.strip_suffix('}') else {
            return;
        };
        let hash = sha256_hex(&body_json);
        let line = format!("{prefix},\"hash\":\"{hash}\"}}");

        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(meta) = std::fs::metadata(path)
            && meta.len() >= self.max_bytes
        {
            let _ = std::fs::rename(path, &rotated);
        }
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
            set_file_private(path);
            if writeln!(f, "{line}").is_ok() {
                *last_hash = Some(hash);
            }
        }
    }
}

pub(crate) fn rotated_audit_path(path: &Path) -> PathBuf {
    let mut rotated = path.as_os_str().to_os_string();
    rotated.push(".1");
    PathBuf::from(rotated)
}

fn read_tail_hash(active: &Path, rotated: &Path) -> Option<String> {
    extract_last_line_hash(active).or_else(|| extract_last_line_hash(rotated))
}

fn extract_last_line_hash(path: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(path).ok()?;
    let last = raw.lines().rev().find(|l| !l.trim().is_empty())?;
    let val: Value = serde_json::from_str(last).ok()?;
    let h = val.get("hash")?.as_str()?;
    (h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())).then(|| h.to_string())
}

/// Redaksi field sensitif (token/secret/password/api_key/cookie/header auth) sebelum ditulis ke log.
pub fn redact_value(val: &Value) -> Value {
    match val {
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, v) in map {
                let low = k.to_ascii_lowercase();
                if low.contains("token")
                    || low.contains("secret")
                    || low.contains("password")
                    || low.contains("api_key")
                    || low.contains("apikey")
                    || low.contains("auth")
                    || low.contains("cookie")
                    || low == "local_storage"
                    || low == "extra_headers"
                {
                    out.insert(k.clone(), Value::String("[REDACTED]".into()));
                } else {
                    out.insert(k.clone(), redact_value(v));
                }
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(redact_value).collect()),
        Value::String(s) if s.len() > 240 => {
            let mut end = 120.min(s.len());
            while end > 0 && !s.is_char_boundary(end) {
                end -= 1;
            }
            Value::String(format!("{}…({}B)", &s[..end], s.len()))
        }
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::helpers::audit_verify::verify_audit_chain;
    use serde_json::json;

    #[test]
    fn redacts_sensitive_keys_rotates_and_preserves_hash_chain() {
        let input = json!({
            "url": "http://localhost:5173",
            "api_key": "secret123",
            "extra_headers": { "X-Key": "abc" },
            "nested": { "token": "abc" }
        });
        let out = redact_value(&input);
        assert_eq!(out["api_key"], "[REDACTED]");
        assert_eq!(out["extra_headers"], "[REDACTED]");
        assert_eq!(out["nested"]["token"], "[REDACTED]");

        let dir = std::env::temp_dir().join(format!("noctis_audit_rot_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let log_path = dir.join("audit.jsonl");
        let logger = AuditLogger::new(Some(log_path.clone()), 1024);
        for i in 0..20 {
            logger.record("qa_inspect", &json!({"i": i, "pad": "x".repeat(80)}), true, 1, "ok");
        }
        assert!(dir.join("audit.jsonl.1").exists(), "log harus ter-rotate ke audit.jsonl.1");
        let report = verify_audit_chain(Some(&log_path)).unwrap();
        assert!(report.ok, "rantai hash harus valid lintas rotasi: {:?}", report.errors);
        assert!(report.chained_entries > 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
