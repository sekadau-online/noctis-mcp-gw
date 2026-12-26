use crate::helpers::auth::CallerContext;
use crate::mcp::protocol::{ToolDef, ToolResult};
use crate::mcp::registry::{AppContext, BoxFuture, Tool};
use crate::memory::lease_guard::{ClaimAcquireOpts, ClaimRenewOpts};
use crate::monitor::alerts::notify_alert_async;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
struct CoordClaimArgs {
    action: String,
    project: Option<String>,
    resource: Option<String>,
    #[serde(default)]
    resources: Vec<String>,
    owner: Option<String>,
    #[serde(default)]
    purpose: String,
    ttl_secs: Option<u64>,
    max_lease_duration_secs: Option<u64>,
    lease_token: Option<String>,
    progress_step: Option<i64>,
    progress_hash: Option<String>,
    #[serde(default)]
    require_progress: bool,
    #[serde(default)]
    auto_release_on_conflict: bool,
    #[serde(default)]
    reclaim_own: bool,
    #[serde(default)]
    release_all: bool,
    #[serde(default)]
    reason: String,
    grace_secs: Option<u64>,
    #[serde(default)]
    force: bool,
}

pub struct CoordClaimTool;

impl Tool for CoordClaimTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "coord_claim".into(),
            description: "Koordinasi lease/lock resource ber-TTL & fencing epoch monotonic (acquire/renew/release/drain/break/list) di SQLite atomik, anti-zombie heartbeat, & anti-deadlock multi-resource.".into(),
            input_schema: json!({
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": { "type": "string", "enum": ["acquire", "renew", "heartbeat", "release", "drain", "break", "list"] },
                    "project": { "type": "string", "description": "Nama proyek (wajib kecuali sesi dikunci --project)" },
                    "resource": { "type": "string", "description": "ID resource tunggal (mis. 'src/chart.ts' atau 'port:5173')" },
                    "resources": { "type": "array", "items": { "type": "string" }, "description": "Daftar resource untuk claim/release atomik terurut leksikografis (anti-deadlock)" },
                    "owner": { "type": "string", "description": "Nama agen (otomatis memakai identitas token pada mode HTTP ber-auth)" },
                    "purpose": { "type": "string", "description": "Ringkasan tugas singkat" },
                    "ttl_secs": { "type": "integer", "minimum": 15, "maximum": 3600 },
                    "max_lease_duration_secs": { "type": "integer", "minimum": 60, "maximum": 14400, "description": "Batas keras total durasi lease (hard cap)" },
                    "lease_token": { "type": "string", "description": "Fencing token aktif (wajib untuk action='renew'/'heartbeat')" },
                    "progress_step": { "type": "integer", "minimum": 0, "description": "Step counter monotonic bukti kemajuan kerja pada heartbeat" },
                    "progress_hash": { "type": "string", "description": "Hash progres yang berubah sebagai bukti kemajuan kerja pada heartbeat" },
                    "require_progress": { "type": "boolean", "default": false, "description": "Wajibkan progress_step naik atau progress_hash berubah di setiap renew" },
                    "auto_release_on_conflict": { "type": "boolean", "default": false, "description": "Lepas otomatis lock yang sedang dipegang agen bila konflik/deadlock terjadi" },
                    "reclaim_own": { "type": "boolean", "default": false, "description": "Ambil alih ulang claim aktif milik owner sendiri (naikkan epoch & terbitkan lease_token baru pasca-hang/compaction)" },
                    "release_all": { "type": "boolean", "default": false, "description": "Pada action='release', lepas seluruh claim milik agen pada proyek ini" },
                    "reason": { "type": "string", "description": "Alasan preemption untuk action='drain' atau 'break' (dicatat ke audit.jsonl)" },
                    "grace_secs": { "type": "integer", "minimum": 5, "maximum": 300, "description": "Masa tenggang detik saat action='drain'" },
                    "force": { "type": "boolean", "default": false, "description": "Admin override untuk action='release' (memutus lease & menaikkan epoch)" }
                }
            }),
        }
    }

    fn run<'a>(
        &'a self,
        args: Value,
        ctx: &'a AppContext,
        caller: &'a CallerContext,
    ) -> BoxFuture<'a, ToolResult> {
        Box::pin(async move {
            let input: CoordClaimArgs = match serde_json::from_value(args) {
                Ok(v) => v,
                Err(e) => return ToolResult::error(format!("argumen coord_claim tidak valid: {e}")),
            };
            let project = match ctx.policy.resolve_project(input.project.as_deref(), caller) {
                Ok(Some(p)) => p,
                Ok(None) => return ToolResult::error("field 'project' wajib diisi untuk coord_claim"),
                Err(e) => return ToolResult::error(e),
            };
            let owner = resolve_owner(caller, input.owner.as_deref());

            match input.action.as_str() {
                "list" => match ctx.memory.claim_list(&project) {
                    Ok(claims) => json_ok(json!({ "project": project, "count": claims.len(), "claims": claims })),
                    Err(e) => ToolResult::error(e),
                },
                "acquire" => handle_acquire(&input, &project, &owner, ctx, caller),
                "renew" | "heartbeat" => handle_renew(&input, &project, &owner, ctx, caller),
                "release" => handle_release(&input, &project, &owner, ctx, caller),
                "drain" => handle_preempt(false, &input, &project, &owner, ctx, caller),
                "break" => handle_preempt(true, &input, &project, &owner, ctx, caller),
                other => ToolResult::error(format!("action '{other}' tidak didukung")),
            }
        })
    }
}

fn handle_acquire(input: &CoordClaimArgs, project: &str, owner: &str, ctx: &AppContext, caller: &CallerContext) -> ToolResult {
    if let Err(e) = caller.require_write("coord_claim:acquire") {
        return ToolResult::error(e);
    }
    let ttl = input.ttl_secs.unwrap_or(ctx.policy.default_claim_ttl_secs);
    let max_cap = input
        .max_lease_duration_secs
        .unwrap_or(ctx.policy.max_claim_duration_secs)
        .min(ctx.policy.max_claim_duration_secs.max(ttl));
    let opts = ClaimAcquireOpts {
        ttl_secs: ttl, max_lease_duration_secs: max_cap,
        require_progress: input.require_progress || ctx.policy.require_progress_heartbeat,
        progress_step: input.progress_step.unwrap_or(0).max(0),
        progress_hash: input.progress_hash.clone().unwrap_or_default(),
        auto_release_on_conflict: input.auto_release_on_conflict,
        reclaim_own: input.reclaim_own,
        holder_session: caller.session_id.clone().unwrap_or_default(),
    };
    if !input.resources.is_empty() {
        match ctx.memory.claim_acquire_many(project, &input.resources, owner, &input.purpose, opts) {
            Ok(claims) => json_ok(json!({ "status": "acquired", "count": claims.len(), "claims": claims })),
            Err(e) => ToolResult::error(e),
        }
    } else if let Some(res) = input.resource.as_deref() {
        match ctx.memory.claim_acquire_opts(project, res, owner, &input.purpose, opts) {
            Ok(claim) => json_ok(json!({ "status": "acquired", "claim": claim })),
            Err(e) => ToolResult::error(e),
        }
    } else {
        ToolResult::error("field 'resource' atau 'resources' wajib diisi untuk action='acquire'")
    }
}

fn handle_renew(input: &CoordClaimArgs, project: &str, owner: &str, ctx: &AppContext, caller: &CallerContext) -> ToolResult {
    if let Err(e) = caller.require_write("coord_claim:renew") {
        return ToolResult::error(e);
    }
    let Some(resource) = input.resource.as_deref() else {
        return ToolResult::error("field 'resource' wajib diisi untuk action='renew'");
    };
    let Some(token) = input.lease_token.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return ToolResult::error("409 CAS_CONFLICT: field 'lease_token' wajib diisi untuk action='renew'");
    };
    let opts = ClaimRenewOpts {
        lease_token: token.into(), ttl_secs: input.ttl_secs.unwrap_or(ctx.policy.default_claim_ttl_secs),
        progress_step: input.progress_step, progress_hash: input.progress_hash.clone(),
        purpose: (!input.purpose.trim().is_empty()).then(|| input.purpose.clone()),
    };
    match ctx.memory.claim_renew(project, resource, owner, opts) {
        Ok(claim) => json_ok(json!({ "status": "renewed", "claim": claim })),
        Err(e) => ToolResult::error(e),
    }
}

fn handle_release(input: &CoordClaimArgs, project: &str, owner: &str, ctx: &AppContext, caller: &CallerContext) -> ToolResult {
    if let Err(e) = caller.require_write("coord_claim:release") {
        return ToolResult::error(e);
    }
    if input.release_all {
        return match ctx.memory.claim_release_owner_all(project, owner) {
            Ok(released) => json_ok(json!({ "status": "released", "count": released.len(), "resources": released })),
            Err(e) => ToolResult::error(e),
        };
    }
    if !input.resources.is_empty() {
        return match ctx.memory.claim_release_many(project, &input.resources, owner) {
            Ok(released) => json_ok(json!({ "status": "released", "count": released.len(), "resources": released })),
            Err(e) => ToolResult::error(e),
        };
    }
    if input.force {
        return handle_preempt(true, input, project, owner, ctx, caller);
    }
    let Some(resource) = input.resource.as_deref() else {
        return ToolResult::error("field 'resource', 'resources', atau 'release_all' wajib diisi untuk action='release'");
    };
    match ctx.memory.claim_release_fenced(project, resource, owner, input.lease_token.as_deref(), false) {
        Ok(true) => ToolResult::text(format!("claim '{project}/{resource}' dilepas oleh '{owner}'")),
        Ok(false) => ToolResult::text(format!("tidak ada claim aktif pada '{project}/{resource}'")),
        Err(e) => ToolResult::error(e),
    }
}

fn handle_preempt(hard_break: bool, input: &CoordClaimArgs, project: &str, actor: &str, ctx: &AppContext, caller: &CallerContext) -> ToolResult {
    let op = if hard_break { "coord_claim:break" } else { "coord_claim:drain" };
    if let Err(e) = caller.require_admin(op) {
        return ToolResult::error(e);
    }
    let Some(resource) = input.resource.as_deref() else {
        return ToolResult::error(format!("field 'resource' wajib diisi untuk '{op}'"));
    };
    let reason = if input.reason.trim().is_empty() {
        if hard_break { "admin break-lease override" } else { "operator drain requested" }
    } else {
        input.reason.trim()
    };
    let outcome = if hard_break {
        ctx.memory.claim_break(project, resource, actor, reason)
    } else {
        ctx.memory.claim_drain(project, resource, actor, reason, input.grace_secs.unwrap_or(30))
    };
    match outcome {
        Ok(res) => {
            ctx.audit.record_ctx(
                if hard_break { "coord_claim_break" } else { "coord_claim_drain" },
                Some(actor), Some(project),
                &json!({
                    "broken_by": actor, "previous_owner": res.previous_owner, "reason": reason,
                    "project": project, "resource": resource,
                    "previous_epoch": res.previous_epoch, "new_epoch": res.new_epoch, "state": res.state
                }),
                true, 0,
                if hard_break { "lease diputus paksa (break-lease)" } else { "lease masuk state draining" },
            );
            if res.broken {
                let ev = if hard_break { "lease_break" } else { "lease_drain" };
                notify_alert_async(
                    ctx.policy.alert_webhook_url.as_deref(),
                    &format!("{ev}:{project}:{resource}"),
                    format!("{ev} '{project}/{resource}' oleh '{actor}' (alasan: {reason})"),
                    json!({ "project": project, "resource": resource, "broken_by": actor, "previous_owner": res.previous_owner, "reason": reason }),
                );
            }
            json_ok(json!({ "status": res.state, "broken_by": actor, "reason": reason, "result": res }))
        }
        Err(e) => ToolResult::error(e),
    }
}

fn resolve_owner(caller: &CallerContext, requested: Option<&str>) -> String {
    if caller.authenticated {
        caller.agent_id.clone()
    } else {
        requested.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(|| caller.agent_id.clone())
    }
}

fn json_ok(val: Value) -> ToolResult {
    ToolResult::text(serde_json::to_string(&val).unwrap_or_default())
}
