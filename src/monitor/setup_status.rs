use crate::helpers::atomic_io::write_atomic;
use crate::helpers::auth::MonitorCaller;
use crate::helpers::setup::{default_agy_mcp_config, default_data_dir};
use crate::monitor::state::MonitorRuntime;
use crate::policy::Policy;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Status instalasi lengkap untuk tab `System & Setup` (khusus `role: admin`).
pub fn admin_setup_status(rt: &MonitorRuntime, caller: &MonitorCaller) -> Result<Value, String> {
    caller.require_admin("setup_status")?;
    let ctx = rt.current_ctx();
    let policy_path = resolved_policy_path(rt);
    let mcp_cfg = default_agy_mcp_config().ok();
    let tokens: Vec<Value> = ctx
        .policy
        .monitor_tokens
        .iter()
        .map(|t| {
            json!({
                "agent_id": t.agent_id,
                "role": t.role,
                "allowed_projects": t.allowed_projects,
            })
        })
        .collect();
    let mcp_tokens: Vec<Value> = ctx
        .policy
        .auth_tokens
        .iter()
        .map(|t| {
            json!({
                "agent_id": t.agent_id,
                "role": t.role,
                "allowed_projects": t.allowed_projects,
            })
        })
        .collect();
    Ok(json!({
        "policy_path": policy_path.display().to_string(),
        "policy_exists": policy_path.exists(),
        "memory_db": ctx.policy.memory_db.display().to_string(),
        "output_dir": ctx.policy.output_dir.display().to_string(),
        "audit_log": ctx.policy.audit_log.as_ref().map(|p| p.display().to_string()),
        "binary_path": std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default(),
        "mcp_config_path": mcp_cfg.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
        "mcp_registered": mcp_cfg.as_deref().map(is_agy_registered).unwrap_or(false),
        "chromium_bin": ctx.policy.chromium_bin.display().to_string(),
        "chromium_detected": ctx.policy.chromium_bin.exists(),
        "update_enabled": ctx.policy.update_enabled,
        "update_public_key_configured": ctx.policy.update_public_key_hex.is_some(),
        "alert_webhook_url": ctx.policy.alert_webhook_url,
        "alert_error_threshold": ctx.policy.alert_error_threshold,
        "service": crate::monitor::service::service_status(),
        "monitor_tokens": tokens,
        "auth_tokens": mcp_tokens,
    }))
}

pub(crate) fn resolved_policy_path(rt: &MonitorRuntime) -> PathBuf {
    rt.policy_path.clone().unwrap_or_else(|| {
        default_data_dir()
            .map(|d| d.join("policy.json"))
            .unwrap_or_else(|_| PathBuf::from("./policy.json"))
    })
}

pub(crate) fn resolve_mcp_cfg(custom: Option<&str>) -> Result<PathBuf, String> {
    match custom.map(str::trim).filter(|s| !s.is_empty()) {
        Some(p) => Ok(PathBuf::from(p)),
        None => default_agy_mcp_config(),
    }
}

pub(crate) fn is_agy_registered(cfg_path: &Path) -> bool {
    let Ok(raw) = std::fs::read_to_string(cfg_path) else {
        return false;
    };
    let Ok(v) = serde_json::from_str::<Value>(&raw) else {
        return false;
    };
    v.get("mcpServers")
        .and_then(|s| s.get("noctis-mcp-gw"))
        .is_some()
}

pub(crate) fn clean_agent_id(raw: Option<&str>, fallback: &str) -> String {
    let s = raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback);
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(48)
        .collect()
}

pub(crate) fn save_policy_file(path: &Path, pol: &Policy) -> Result<(), String> {
    let body =
        serde_json::to_string_pretty(pol).map_err(|e| format!("gagal serialize policy: {e}"))?;
    write_atomic(path, format!("{body}\n").as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}
