use crate::helpers::auth::CallerContext;
use crate::mcp::protocol::{ToolDef, ToolResult};
use crate::mcp::registry::{AppContext, BoxFuture, Tool};
use crate::tools::coord_claim_ops::{
    handle_acquire, handle_preempt, handle_release, handle_renew,
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
pub(crate) struct CoordClaimArgs {
    pub action: String,
    pub project: Option<String>,
    pub resource: Option<String>,
    #[serde(default)]
    pub resources: Vec<String>,
    pub owner: Option<String>,
    #[serde(default)]
    pub purpose: String,
    pub ttl_secs: Option<u64>,
    pub max_lease_duration_secs: Option<u64>,
    pub lease_token: Option<String>,
    pub progress_step: Option<i64>,
    pub progress_hash: Option<String>,
    #[serde(default)]
    pub require_progress: bool,
    #[serde(default)]
    pub auto_release_on_conflict: bool,
    #[serde(default)]
    pub reclaim_own: bool,
    #[serde(default)]
    pub release_all: bool,
    #[serde(default)]
    pub reason: String,
    pub grace_secs: Option<u64>,
    #[serde(default)]
    pub force: bool,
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
                Ok(None) => {
                    return ToolResult::error("field 'project' wajib diisi untuk coord_claim");
                }
                Err(e) => return ToolResult::error(e),
            };
            let owner = resolve_owner(caller, input.owner.as_deref());

            match input.action.as_str() {
                "list" => match ctx.memory.claim_list(&project) {
                    Ok(claims) => {
                        json_ok(json!({ "project": project, "count": claims.len(), "claims": claims }))
                    }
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

fn resolve_owner(caller: &CallerContext, requested: Option<&str>) -> String {
    if caller.authenticated {
        caller.agent_id.clone()
    } else {
        requested
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| caller.agent_id.clone())
    }
}

pub(crate) fn json_ok(val: Value) -> ToolResult {
    ToolResult::text(serde_json::to_string(&val).unwrap_or_default())
}
