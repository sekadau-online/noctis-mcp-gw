use crate::helpers::auth::CallerContext;
use crate::mcp::protocol::{ToolDef, ToolResult};
use crate::mcp::registry::{AppContext, BoxFuture, Tool};
use serde_json::{Value, json};

pub struct GwStatusTool;

impl Tool for GwStatusTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "gw_status".into(),
            description: "Tampilkan policy keamanan aktif, allowlist host/folder, anggaran token, dan status browser Chromium pool.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }),
        }
    }

    fn run<'a>(
        &'a self,
        _args: Value,
        ctx: &'a AppContext,
        caller: &'a CallerContext,
    ) -> BoxFuture<'a, ToolResult> {
        Box::pin(async move {
            let running = ctx.browser.is_running().await;
            let mem_stats = ctx.memory.stats_if_exists();
            let p = &ctx.policy;
            let info = json!({
                "gateway": env!("CARGO_PKG_NAME"),
                "version": env!("CARGO_PKG_VERSION"),
                "caller": {
                    "agent_id": caller.agent_id,
                    "role": caller.role,
                    "authenticated": caller.authenticated
                },
                "browser_running": running,
                "available_page_slots": ctx.browser.available_slots(),
                "chromium_bin": p.chromium_bin,
                "allowed_hosts": p.allowed_hosts,
                "allowed_ports": p.allowed_ports,
                "allow_all_local_ports": p.allow_all_local_ports,
                "output_dir": p.output_dir,
                "memory_db": p.memory_db,
                "require_project_scope": p.require_project_scope,
                "locked_project": p.locked_project,
                "auth_tokens_configured": p.auth_tokens.len(),
                "memory_stats": mem_stats,
                "limits": {
                    "max_text_bytes": p.max_text_bytes,
                    "max_image_width": p.max_image_width,
                    "jpeg_quality": p.jpeg_quality,
                    "action_timeout_ms": p.action_timeout_ms,
                    "max_actions_per_call": p.max_actions_per_call,
                    "max_memory_results": p.max_memory_results,
                    "max_memory_content_bytes": p.max_memory_content_bytes,
                    "default_checkpoint_ttl_secs": p.default_checkpoint_ttl_secs,
                    "auto_purge_interval_secs": p.auto_purge_interval_secs,
                    "default_claim_ttl_secs": p.default_claim_ttl_secs,
                    "max_claim_duration_secs": p.max_claim_duration_secs,
                    "require_lease_for_writes": p.require_lease_for_writes,
                    "require_progress_heartbeat": p.require_progress_heartbeat,
                    "max_concurrent_pages": p.max_concurrent_pages,
                    "http_rpm_per_agent": p.http_rpm_per_agent,
                    "max_audit_bytes": p.max_audit_bytes,
                    "browser_idle_secs": p.browser_idle_secs
                }
            });
            ToolResult::text(serde_json::to_string(&info).unwrap_or_default())
        })
    }
}
