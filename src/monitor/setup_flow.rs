use crate::helpers::auth::{MonitorCaller, MonitorRole, MonitorTokenEntry, sha256_hex};
use crate::helpers::setup::{
    default_agy_mcp_config, default_data_dir, init_data_dir, register_agy_mcp,
};
pub use crate::monitor::setup_status::admin_setup_status;
pub(crate) use crate::monitor::setup_status::{
    clean_agent_id, is_agy_registered, resolve_mcp_cfg, resolved_policy_path, save_policy_file,
};
use crate::monitor::setup_tokens::MIN_TOKEN_LEN;
use crate::monitor::state::MonitorRuntime;
use crate::policy::Policy;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Debug, Deserialize)]
pub struct FirstRunSetupReq {
    pub setup_code: Option<String>,
    pub admin_id: Option<String>,
    pub admin_token: String,
    #[serde(default = "default_true")]
    pub init_data: bool,
    #[serde(default = "default_true")]
    pub register_agy: bool,
    pub agy_agent_id: Option<String>,
    pub mcp_config_path: Option<String>,
    #[serde(default = "default_true")]
    pub update_enabled: bool,
}

#[derive(Debug, Deserialize)]
pub struct AdminInitReq {
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Deserialize)]
pub struct AdminRegisterAgyReq {
    pub agent_id: Option<String>,
    pub mcp_config_path: Option<String>,
}

fn default_true() -> bool {
    true
}

/// Info publik minimal untuk mendeteksi apakah First-Run Wizard perlu ditampilkan.
pub fn public_setup_info(rt: &MonitorRuntime) -> Value {
    if !rt.needs_setup() {
        return json!({ "setup_required": false });
    }
    let ctx = rt.current_ctx();
    let policy_path = resolved_policy_path(rt);
    let mcp_cfg = default_agy_mcp_config().ok();
    json!({
        "setup_required": true,
        "requires_code": rt.setup_requires_code(),
        "policy_path": policy_path.display().to_string(),
        "policy_exists": policy_path.exists(),
        "default_mcp_config": mcp_cfg.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
        "mcp_registered": mcp_cfg.as_deref().map(is_agy_registered).unwrap_or(false),
        "chromium_bin": ctx.policy.chromium_bin.display().to_string(),
        "chromium_detected": ctx.policy.chromium_bin.exists(),
    })
}

/// Eksekusi First-Run Setup Wizard: buat folder data + `policy.json` + registrasi MCP + hot-reload.
pub fn complete_first_run(
    rt: &MonitorRuntime,
    req: FirstRunSetupReq,
) -> Result<(MonitorCaller, Value), String> {
    if !rt.needs_setup() {
        return Err(
            "setup awal sudah selesai dan terkunci; login sebagai admin untuk mengubah konfigurasi"
                .into(),
        );
    }
    rt.verify_setup_code(req.setup_code.as_deref())?;
    let token = req.admin_token.trim();
    if token.len() < MIN_TOKEN_LEN {
        return Err(format!("token admin minimal {MIN_TOKEN_LEN} karakter"));
    }
    let admin_id = clean_agent_id(req.admin_id.as_deref(), "ops-admin");
    let policy_path = resolved_policy_path(rt);
    let data_dir = policy_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| default_data_dir().unwrap_or_else(|_| PathBuf::from(".")));

    if req.init_data || !policy_path.exists() {
        init_data_dir(&data_dir, false)?;
    }

    let mut pol = if policy_path.exists() {
        Policy::load(Some(&policy_path))?
    } else {
        Policy {
            allowed_ports: vec![5173, 4173, 3000, 8080],
            output_dir: data_dir.join("output"),
            memory_db: data_dir.join("memory.db"),
            audit_log: Some(data_dir.join("audit.jsonl")),
            ..Policy::default()
        }
    };
    pol.update_enabled = req.update_enabled;
    pol.monitor_tokens.push(MonitorTokenEntry {
        agent_id: admin_id.clone(),
        token_sha256: sha256_hex(token),
        role: MonitorRole::Admin,
        allowed_projects: vec!["*".into()],
    });
    save_policy_file(&policy_path, &pol)?;

    let mut registered_path = None;
    if req.register_agy {
        let cfg = resolve_mcp_cfg(req.mcp_config_path.as_deref())?;
        let exe = std::env::current_exe().map_err(|e| format!("gagal baca path binary: {e}"))?;
        let agy_agent = clean_agent_id(req.agy_agent_id.as_deref(), "agy-main");
        register_agy_mcp(&cfg, &exe, &policy_path, &agy_agent)?;
        registered_path = Some(cfg.display().to_string());
    }

    rt.reload_policy(Policy::load(Some(&policy_path))?);
    let caller = MonitorCaller {
        agent_id: admin_id,
        role: MonitorRole::Admin,
        allowed_projects: vec!["*".into()],
    };
    rt.current_ctx().audit.record_ctx(
        "monitor_setup",
        Some(&caller.agent_id),
        None,
        &json!({ "register_agy": req.register_agy }),
        true,
        0,
        "first-run setup selesai dari UI",
    );
    Ok((
        caller.clone(),
        json!({
            "ok": true,
            "caller": caller,
            "policy_path": policy_path.display().to_string(),
            "mcp_config_path": registered_path,
        }),
    ))
}

pub fn admin_run_init(
    rt: &MonitorRuntime,
    caller: &MonitorCaller,
    req: AdminInitReq,
) -> Result<Value, String> {
    caller.require_admin("setup_init")?;
    let policy_path = resolved_policy_path(rt);
    let data_dir = policy_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| default_data_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let existing_tokens = rt.current_ctx().policy.monitor_tokens.clone();
    let out = init_data_dir(&data_dir, req.force)?;
    if req.force && !existing_tokens.is_empty() {
        let mut pol = Policy::load(Some(&out.policy_path))?;
        pol.monitor_tokens = existing_tokens;
        save_policy_file(&out.policy_path, &pol)?;
    }
    rt.reload_policy(Policy::load(Some(&out.policy_path))?);
    Ok(json!({
        "ok": true,
        "data_dir": out.data_dir.display().to_string(),
        "policy_path": out.policy_path.display().to_string(),
        "created_policy": out.created_policy,
    }))
}

pub fn admin_register_agy(
    rt: &MonitorRuntime,
    caller: &MonitorCaller,
    req: AdminRegisterAgyReq,
) -> Result<Value, String> {
    caller.require_admin("setup_register_agy")?;
    let policy_path = resolved_policy_path(rt);
    let cfg = resolve_mcp_cfg(req.mcp_config_path.as_deref())?;
    let exe = std::env::current_exe().map_err(|e| format!("gagal baca path binary: {e}"))?;
    let agent = clean_agent_id(req.agent_id.as_deref(), "agy-main");
    register_agy_mcp(&cfg, &exe, &policy_path, &agent)?;
    rt.current_ctx().audit.record_ctx(
        "monitor_register_agy",
        Some(&caller.agent_id),
        None,
        &json!({ "agent": agent }),
        true,
        0,
        "MCP terdaftar ke Antigravity dari UI",
    );
    Ok(json!({
        "ok": true,
        "mcp_config_path": cfg.display().to_string(),
        "agent_id": agent,
    }))
}
