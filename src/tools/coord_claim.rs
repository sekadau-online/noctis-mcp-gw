use crate::helpers::auth::CallerContext;
use crate::mcp::protocol::{ToolDef, ToolResult};
use crate::mcp::registry::{AppContext, BoxFuture, Tool};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
struct CoordClaimArgs {
    action: String,
    project: Option<String>,
    resource: Option<String>,
    owner: Option<String>,
    #[serde(default)]
    purpose: String,
    ttl_secs: Option<u64>,
    #[serde(default)]
    force: bool,
}

pub struct CoordClaimTool;

impl Tool for CoordClaimTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "coord_claim".into(),
            description: "Koordinasi lease/lock resource ber-TTL (acquire/release/list) di SQLite atomik untuk mencegah dua agen mengedit file, modul, atau port yang sama secara bersamaan.".into(),
            input_schema: json!({
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": { "type": "string", "enum": ["acquire", "release", "list"] },
                    "project": { "type": "string", "description": "Nama proyek (wajib kecuali sesi dikunci --project)" },
                    "resource": { "type": "string", "description": "ID resource yang di-claim (mis. 'src/chart-lite.ts' atau 'port:5173')" },
                    "owner": { "type": "string", "description": "Nama agen (otomatis diabaikan & memakai identitas token saat mode HTTP ber-auth)" },
                    "purpose": { "type": "string", "description": "Ringkasan tugas singkat agar agen lain tahu alasannya" },
                    "ttl_secs": { "type": "integer", "minimum": 15, "maximum": 3600, "description": "Masa aktif lease detik (otomatis lepas bila agen crash)" },
                    "force": { "type": "boolean", "default": false }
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
            // Saat HTTP terautentikasi, identitas owner selalu berasal dari token (anti-spoofing).
            let owner = if caller.authenticated {
                caller.agent_id.clone()
            } else {
                input
                    .owner
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| caller.agent_id.clone())
            };

            match input.action.as_str() {
                "list" => match ctx.memory.claim_list(&project) {
                    Ok(claims) => ToolResult::text(
                        serde_json::to_string_pretty(&json!({
                            "project": project,
                            "count": claims.len(),
                            "claims": claims
                        }))
                        .unwrap_or_default(),
                    ),
                    Err(e) => ToolResult::error(e),
                },
                "acquire" => {
                    if let Err(e) = caller.require_write("coord_claim:acquire") {
                        return ToolResult::error(e);
                    }
                    let Some(resource) = input.resource.as_deref() else {
                        return ToolResult::error("field 'resource' wajib diisi untuk action='acquire'");
                    };
                    let ttl = input.ttl_secs.unwrap_or(ctx.policy.default_claim_ttl_secs);
                    match ctx.memory.claim_acquire(&project, resource, &owner, &input.purpose, ttl) {
                        Ok(rec) => ToolResult::text(
                            serde_json::to_string_pretty(&json!({ "status": "acquired", "claim": rec }))
                                .unwrap_or_default(),
                        ),
                        Err(e) => ToolResult::error(e),
                    }
                }
                "release" => {
                    if let Err(e) = caller.require_write("coord_claim:release") {
                        return ToolResult::error(e);
                    }
                    let Some(resource) = input.resource.as_deref() else {
                        return ToolResult::error("field 'resource' wajib diisi untuk action='release'");
                    };
                    match ctx.memory.claim_release(&project, resource, &owner, input.force) {
                        Ok(true) => ToolResult::text(format!("claim '{project}/{resource}' dilepas oleh '{owner}'")),
                        Ok(false) => ToolResult::text(format!("tidak ada claim aktif pada '{project}/{resource}'")),
                        Err(e) => ToolResult::error(e),
                    }
                }
                other => ToolResult::error(format!("action '{other}' tidak didukung")),
            }
        })
    }
}
