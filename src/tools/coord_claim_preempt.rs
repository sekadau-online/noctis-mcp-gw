use crate::helpers::auth::CallerContext;
use crate::mcp::protocol::ToolResult;
use crate::mcp::registry::AppContext;
use crate::monitor::alerts::notify_alert_async;
use crate::tools::coord_claim::{CoordClaimArgs, json_ok};
use serde_json::json;

/// Tangani preemption lease (`drain` atau `break`) khusus admin dengan audit & alert.
pub(crate) fn handle_preempt(
    hard_break: bool,
    input: &CoordClaimArgs,
    project: &str,
    actor: &str,
    ctx: &AppContext,
    caller: &CallerContext,
) -> ToolResult {
    let op = if hard_break {
        "coord_claim:break"
    } else {
        "coord_claim:drain"
    };
    if let Err(e) = caller.require_admin(op) {
        return ToolResult::error(e);
    }
    let Some(resource) = input.resource.as_deref() else {
        return ToolResult::error(format!("field 'resource' wajib diisi untuk '{op}'"));
    };
    let reason = if input.reason.trim().is_empty() {
        if hard_break {
            "admin break-lease override"
        } else {
            "operator drain requested"
        }
    } else {
        input.reason.trim()
    };
    let outcome = if hard_break {
        ctx.memory.claim_break(project, resource, actor, reason)
    } else {
        ctx.memory.claim_drain(
            project,
            resource,
            actor,
            reason,
            input.grace_secs.unwrap_or(30),
        )
    };
    match outcome {
        Ok(res) => {
            let audit_tool = if hard_break {
                "coord_claim_break"
            } else {
                "coord_claim_drain"
            };
            let summary = if hard_break {
                "lease diputus paksa (break-lease)"
            } else {
                "lease masuk state draining"
            };
            ctx.audit.record_ctx(
                audit_tool,
                Some(actor),
                Some(project),
                &json!({
                    "broken_by": actor,
                    "previous_owner": res.previous_owner,
                    "reason": reason,
                    "project": project,
                    "resource": resource,
                    "previous_epoch": res.previous_epoch,
                    "new_epoch": res.new_epoch,
                    "state": res.state,
                }),
                true,
                0,
                summary,
            );
            if res.broken {
                let ev = if hard_break {
                    "lease_break"
                } else {
                    "lease_drain"
                };
                notify_alert_async(
                    ctx.policy.alert_webhook_url.as_deref(),
                    ctx.policy.allow_local_webhook,
                    &format!("{ev}:{project}:{resource}"),
                    format!("{ev} '{project}/{resource}' oleh '{actor}' (alasan: {reason})"),
                    json!({
                        "project": project,
                        "resource": resource,
                        "broken_by": actor,
                        "previous_owner": res.previous_owner,
                        "reason": reason,
                    }),
                );
            }
            json_ok(json!({
                "status": res.state,
                "broken_by": actor,
                "reason": reason,
                "result": res,
            }))
        }
        Err(e) => ToolResult::error(e),
    }
}
