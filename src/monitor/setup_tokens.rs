use crate::helpers::auth::{
    AgentRole, MonitorCaller, MonitorRole, MonitorTokenEntry, TokenPolicyEntry, sha256_hex,
};
use crate::monitor::setup_flow::{clean_agent_id, resolved_policy_path, save_policy_file};
use crate::monitor::state::MonitorRuntime;
use crate::policy::Policy;
use serde::Deserialize;
use serde_json::{Value, json};

/// Panjang minimum token monitor/MCP agar aman disimpan sebagai hash SHA-256.
pub const MIN_TOKEN_LEN: usize = 16;

#[derive(Debug, Deserialize)]
pub struct AdminAddTokenReq {
    pub agent_id: String,
    pub token: String,
    #[serde(default = "default_read")]
    pub role: MonitorRole,
    #[serde(default)]
    pub allowed_projects: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct AdminDeleteTokenReq {
    pub agent_id: String,
}

#[derive(Debug, Deserialize)]
pub struct ToggleUpdateReq {
    pub enabled: bool,
}

#[derive(Debug, Deserialize)]
pub struct AdminAddMcpTokenReq {
    pub agent_id: String,
    pub token: String,
    #[serde(default = "default_write")]
    pub role: AgentRole,
    #[serde(default)]
    pub allowed_projects: Vec<String>,
}

fn default_write() -> AgentRole {
    AgentRole::Write
}

fn default_read() -> MonitorRole {
    MonitorRole::Read
}

pub fn admin_add_token(
    rt: &MonitorRuntime,
    caller: &MonitorCaller,
    req: AdminAddTokenReq,
) -> Result<Value, String> {
    caller.require_admin("manage_tokens")?;
    let aid = clean_agent_id(Some(&req.agent_id), "");
    if aid.is_empty() {
        return Err("agent_id wajib diisi".into());
    }
    if req.token.trim().len() < MIN_TOKEN_LEN {
        return Err(format!("token minimal {MIN_TOKEN_LEN} karakter"));
    }
    let policy_path = resolved_policy_path(rt);
    let mut pol = Policy::load(Some(&policy_path))
        .unwrap_or_else(|_| (*rt.current_ctx().policy).clone());
    pol.monitor_tokens.retain(|t| t.agent_id != aid);
    pol.monitor_tokens.push(MonitorTokenEntry {
        agent_id: aid.clone(),
        token_sha256: sha256_hex(req.token.trim()),
        role: req.role,
        allowed_projects: if req.allowed_projects.is_empty() {
            vec!["*".into()]
        } else {
            req.allowed_projects
        },
    });
    save_policy_file(&policy_path, &pol)?;
    rt.reload_policy(Policy::load(Some(&policy_path))?);
    Ok(json!({ "ok": true, "agent_id": aid, "role": req.role }))
}

pub fn admin_delete_token(
    rt: &MonitorRuntime,
    caller: &MonitorCaller,
    req: AdminDeleteTokenReq,
) -> Result<Value, String> {
    caller.require_admin("manage_tokens")?;
    let policy_path = resolved_policy_path(rt);
    let mut pol = Policy::load(Some(&policy_path))
        .unwrap_or_else(|_| (*rt.current_ctx().policy).clone());
    let remaining_admins = pol
        .monitor_tokens
        .iter()
        .filter(|t| t.agent_id != req.agent_id && t.role == MonitorRole::Admin)
        .count();
    if remaining_admins == 0 {
        return Err("tidak boleh menghapus satu-satunya token admin monitor".into());
    }
    let before = pol.monitor_tokens.len();
    pol.monitor_tokens.retain(|t| t.agent_id != req.agent_id);
    if pol.monitor_tokens.len() == before {
        return Err("akun monitor tidak ditemukan".into());
    }
    save_policy_file(&policy_path, &pol)?;
    rt.reload_policy(Policy::load(Some(&policy_path))?);
    Ok(json!({ "ok": true, "deleted": req.agent_id }))
}

pub fn admin_toggle_update(
    rt: &MonitorRuntime,
    caller: &MonitorCaller,
    req: ToggleUpdateReq,
) -> Result<Value, String> {
    caller.require_admin("toggle_update")?;
    let policy_path = resolved_policy_path(rt);
    let mut pol = Policy::load(Some(&policy_path))
        .unwrap_or_else(|_| (*rt.current_ctx().policy).clone());
    pol.update_enabled = req.enabled;
    save_policy_file(&policy_path, &pol)?;
    rt.reload_policy(Policy::load(Some(&policy_path))?);
    Ok(json!({ "ok": true, "update_enabled": req.enabled }))
}

pub fn admin_add_mcp_token(
    rt: &MonitorRuntime,
    caller: &MonitorCaller,
    req: AdminAddMcpTokenReq,
) -> Result<Value, String> {
    caller.require_admin("manage_mcp_tokens")?;
    let aid = clean_agent_id(Some(&req.agent_id), "");
    if aid.is_empty() {
        return Err("agent_id MCP wajib diisi".into());
    }
    if req.token.trim().len() < MIN_TOKEN_LEN {
        return Err(format!("token MCP minimal {MIN_TOKEN_LEN} karakter"));
    }
    let policy_path = resolved_policy_path(rt);
    let mut pol = Policy::load(Some(&policy_path))
        .unwrap_or_else(|_| (*rt.current_ctx().policy).clone());
    pol.auth_tokens.retain(|t| t.agent_id != aid);
    pol.auth_tokens.push(TokenPolicyEntry {
        agent_id: aid.clone(),
        token_sha256: sha256_hex(req.token.trim()),
        role: req.role,
        allowed_projects: if req.allowed_projects.is_empty() {
            vec!["*".into()]
        } else {
            req.allowed_projects
        },
    });
    save_policy_file(&policy_path, &pol)?;
    rt.reload_policy(Policy::load(Some(&policy_path))?);
    Ok(json!({ "ok": true, "agent_id": aid, "role": req.role }))
}

pub fn admin_delete_mcp_token(
    rt: &MonitorRuntime,
    caller: &MonitorCaller,
    req: AdminDeleteTokenReq,
) -> Result<Value, String> {
    caller.require_admin("manage_mcp_tokens")?;
    let policy_path = resolved_policy_path(rt);
    let mut pol = Policy::load(Some(&policy_path))
        .unwrap_or_else(|_| (*rt.current_ctx().policy).clone());
    let before = pol.auth_tokens.len();
    pol.auth_tokens.retain(|t| t.agent_id != req.agent_id);
    if pol.auth_tokens.len() == before {
        return Err("token MCP tidak ditemukan".into());
    }
    save_policy_file(&policy_path, &pol)?;
    rt.reload_policy(Policy::load(Some(&policy_path))?);
    Ok(json!({ "ok": true, "deleted": req.agent_id }))
}
