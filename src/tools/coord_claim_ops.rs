use crate::helpers::auth::CallerContext;
use crate::mcp::protocol::ToolResult;
use crate::mcp::registry::AppContext;
use crate::memory::lease_guard::{ClaimAcquireOpts, ClaimRenewOpts};
use crate::tools::coord_claim::{CoordClaimArgs, json_ok};
pub(crate) use crate::tools::coord_claim_preempt::handle_preempt;
use serde_json::json;

pub(crate) fn handle_acquire(
    input: &CoordClaimArgs,
    project: &str,
    owner: &str,
    ctx: &AppContext,
    caller: &CallerContext,
) -> ToolResult {
    if let Err(e) = caller.require_write("coord_claim:acquire") {
        return ToolResult::error(e);
    }
    let ttl = input.ttl_secs.unwrap_or(ctx.policy.default_claim_ttl_secs);
    let max_cap = input
        .max_lease_duration_secs
        .unwrap_or(ctx.policy.max_claim_duration_secs)
        .min(ctx.policy.max_claim_duration_secs.max(ttl));
    let opts = ClaimAcquireOpts {
        ttl_secs: ttl,
        max_lease_duration_secs: max_cap,
        require_progress: input.require_progress || ctx.policy.require_progress_heartbeat,
        progress_step: input.progress_step.unwrap_or(0).max(0),
        progress_hash: input.progress_hash.clone().unwrap_or_default(),
        auto_release_on_conflict: input.auto_release_on_conflict,
        reclaim_own: input.reclaim_own,
        holder_session: caller.session_id.clone().unwrap_or_default(),
    };
    if !input.resources.is_empty() {
        match ctx
            .memory
            .claim_acquire_many(project, &input.resources, owner, &input.purpose, opts)
        {
            Ok(claims) => {
                json_ok(json!({ "status": "acquired", "count": claims.len(), "claims": claims }))
            }
            Err(e) => ToolResult::error(e),
        }
    } else if let Some(res) = input.resource.as_deref() {
        match ctx
            .memory
            .claim_acquire_opts(project, res, owner, &input.purpose, opts)
        {
            Ok(claim) => json_ok(json!({ "status": "acquired", "claim": claim })),
            Err(e) => ToolResult::error(e),
        }
    } else {
        ToolResult::error(
            "field 'resource' atau 'resources' wajib diisi untuk action='acquire'",
        )
    }
}

pub(crate) fn handle_renew(
    input: &CoordClaimArgs,
    project: &str,
    owner: &str,
    ctx: &AppContext,
    caller: &CallerContext,
) -> ToolResult {
    if let Err(e) = caller.require_write("coord_claim:renew") {
        return ToolResult::error(e);
    }
    let Some(resource) = input.resource.as_deref() else {
        return ToolResult::error("field 'resource' wajib diisi untuk action='renew'");
    };
    let Some(token) = input
        .lease_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return ToolResult::error(
            "409 CAS_CONFLICT: field 'lease_token' wajib diisi untuk action='renew'",
        );
    };
    let opts = ClaimRenewOpts {
        lease_token: token.into(),
        ttl_secs: input.ttl_secs.unwrap_or(ctx.policy.default_claim_ttl_secs),
        progress_step: input.progress_step,
        progress_hash: input.progress_hash.clone(),
        purpose: (!input.purpose.trim().is_empty()).then(|| input.purpose.clone()),
    };
    match ctx.memory.claim_renew(project, resource, owner, opts) {
        Ok(claim) => json_ok(json!({ "status": "renewed", "claim": claim })),
        Err(e) => ToolResult::error(e),
    }
}

pub(crate) fn handle_release(
    input: &CoordClaimArgs,
    project: &str,
    owner: &str,
    ctx: &AppContext,
    caller: &CallerContext,
) -> ToolResult {
    if let Err(e) = caller.require_write("coord_claim:release") {
        return ToolResult::error(e);
    }
    if input.release_all {
        return match ctx.memory.claim_release_owner_all(project, owner) {
            Ok(released) => json_ok(json!({
                "status": "released",
                "count": released.len(),
                "resources": released,
            })),
            Err(e) => ToolResult::error(e),
        };
    }
    if !input.resources.is_empty() {
        return match ctx
            .memory
            .claim_release_many(project, &input.resources, owner)
        {
            Ok(released) => json_ok(json!({
                "status": "released",
                "count": released.len(),
                "resources": released,
            })),
            Err(e) => ToolResult::error(e),
        };
    }
    if input.force {
        return handle_preempt(true, input, project, owner, ctx, caller);
    }
    let Some(resource) = input.resource.as_deref() else {
        return ToolResult::error(
            "field 'resource', 'resources', atau 'release_all' wajib diisi untuk action='release'",
        );
    };
    match ctx.memory.claim_release_fenced(
        project,
        resource,
        owner,
        input.lease_token.as_deref(),
        false,
    ) {
        Ok(true) => ToolResult::text(format!("claim '{project}/{resource}' dilepas oleh '{owner}'")),
        Ok(false) => {
            ToolResult::text(format!("tidak ada claim aktif pada '{project}/{resource}'"))
        }
        Err(e) => ToolResult::error(e),
    }
}
