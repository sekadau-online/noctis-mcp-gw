use crate::helpers::auth::MonitorCaller;
use crate::helpers::path_guard::validate_project_id;
use crate::mcp::registry::AppContext;
use crate::monitor::alerts::notify_alert_async;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Debug, Deserialize)]
pub struct ReleaseClaimReq {
    pub project: String,
    pub resource: String,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Deserialize)]
pub struct DrainClaimReq {
    pub project: String,
    pub resource: String,
    #[serde(default)]
    pub reason: String,
    pub grace_secs: Option<u64>,
}

pub fn list_claims(
    ctx: &AppContext,
    caller: &MonitorCaller,
    project: Option<&str>,
) -> Result<Value, String> {
    let items = ctx.memory.claim_list_all()?;
    let filtered: Vec<_> = items
        .into_iter()
        .filter(|c| caller.allows_project(&c.project))
        .filter(|c| project.is_none_or(|p| c.project == p))
        .collect();
    Ok(json!({ "claims": filtered }))
}

pub fn force_release_claim(
    ctx: &AppContext,
    caller: &MonitorCaller,
    req: ReleaseClaimReq,
) -> Result<Value, String> {
    caller.require_admin("force_release_claim")?;
    let proj = validate_project_id(&req.project)?;
    if !caller.allows_project(&proj) {
        return Err(format!("akses proyek '{proj}' ditolak"));
    }
    let reason = if req.reason.trim().is_empty() {
        "admin break-lease via monitor"
    } else {
        req.reason.trim()
    };
    let res = ctx
        .memory
        .claim_break(&proj, &req.resource, &caller.agent_id, reason)?;
    ctx.audit.record_ctx(
        "monitor_claim_break",
        Some(&caller.agent_id),
        Some(&proj),
        &json!({
            "broken_by": caller.agent_id,
            "previous_owner": res.previous_owner,
            "reason": reason,
            "project": proj,
            "resource": req.resource,
            "previous_epoch": res.previous_epoch,
            "new_epoch": res.new_epoch,
        }),
        true,
        0,
        "claim diputus paksa (break-lease) oleh admin monitor",
    );
    if res.broken {
        notify_alert_async(
            ctx.policy.alert_webhook_url.as_deref(),
            ctx.policy.allow_local_webhook,
            &format!("lease_break:{proj}:{}", req.resource),
            format!(
                "Break-lease '{proj}/{}' oleh '{}' (alasan: {reason})",
                req.resource, caller.agent_id
            ),
            json!({
                "project": proj,
                "resource": req.resource,
                "broken_by": caller.agent_id,
                "previous_owner": res.previous_owner,
                "reason": reason,
            }),
        );
    }
    Ok(json!({ "released": res.broken, "result": res }))
}

pub fn drain_claim(
    ctx: &AppContext,
    caller: &MonitorCaller,
    req: DrainClaimReq,
) -> Result<Value, String> {
    caller.require_admin("drain_claim")?;
    let proj = validate_project_id(&req.project)?;
    if !caller.allows_project(&proj) {
        return Err(format!("akses proyek '{proj}' ditolak"));
    }
    let reason = if req.reason.trim().is_empty() {
        "admin drain via monitor"
    } else {
        req.reason.trim()
    };
    let res = ctx.memory.claim_drain(
        &proj,
        &req.resource,
        &caller.agent_id,
        reason,
        req.grace_secs.unwrap_or(30),
    )?;
    ctx.audit.record_ctx(
        "monitor_claim_drain",
        Some(&caller.agent_id),
        Some(&proj),
        &json!({
            "broken_by": caller.agent_id,
            "previous_owner": res.previous_owner,
            "reason": reason,
            "project": proj,
            "resource": req.resource,
            "previous_epoch": res.previous_epoch,
            "state": res.state,
        }),
        true,
        0,
        "claim ditandai draining oleh admin monitor",
    );
    if res.broken {
        notify_alert_async(
            ctx.policy.alert_webhook_url.as_deref(),
            ctx.policy.allow_local_webhook,
            &format!("lease_drain:{proj}:{}", req.resource),
            format!(
                "Drain lease '{proj}/{}' oleh '{}' (alasan: {reason})",
                req.resource, caller.agent_id
            ),
            json!({
                "project": proj,
                "resource": req.resource,
                "broken_by": caller.agent_id,
                "previous_owner": res.previous_owner,
                "reason": reason,
            }),
        );
    }
    Ok(json!({ "draining": res.broken, "result": res }))
}
