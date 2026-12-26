use crate::helpers::auth::CallerContext;
use crate::mcp::protocol::{ToolDef, ToolResult};
use crate::mcp::registry::{AppContext, BoxFuture, Tool};
use crate::memory::lease_guard::LeaseGuard;
use crate::memory::schema::{UpsertMemory, VALID_KINDS};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
struct MemWriteArgs {
    #[serde(default = "default_action")]
    action: String,
    project: Option<String>,
    key: String,
    #[serde(default = "default_kind")]
    kind: String,
    #[serde(default)]
    content: String,
    #[serde(default)]
    source: String,
    expected_version: Option<i64>,
    #[serde(default)]
    force: bool,
    #[serde(default)]
    supersedes: Vec<String>,
    ttl_secs: Option<u64>,
    /// Nama resource claim untuk fencing guard (default ke `key` bila `lease_token` diisi).
    resource: Option<String>,
    /// Fencing `lease_token` dari `coord_claim`; ditolak `409 CAS_CONFLICT` bila epoch SQLite lebih tinggi.
    lease_token: Option<String>,
}

fn default_action() -> String { "upsert".into() }
fn default_kind() -> String { "fact".into() }

pub struct MemWriteTool;

impl Tool for MemWriteTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "mem_write".into(),
            description: "Simpan/perbarui (upsert dengan optimistic version CAS & fencing lease_token) atau arsipkan (archive) memori konteks terstruktur di SQLite lokal agar tidak hilang dan tidak saling timpa antar agen.".into(),
            input_schema: json!({
                "type": "object",
                "required": ["key"],
                "properties": {
                    "action": { "type": "string", "enum": ["upsert", "archive"], "default": "upsert" },
                    "project": { "type": "string", "description": "Nama proyek/scope (wajib kecuali sesi terkunci --project)" },
                    "key": { "type": "string", "description": "Kunci unik stabil huruf kecil [a-z0-9._-] maks 48 char (mis. chart-vol-overlay)" },
                    "kind": { "type": "string", "enum": VALID_KINDS, "default": "fact" },
                    "content": { "type": "string", "description": "Ringkasan padat maks 2048 byte (wajib saat upsert; ditolak bila melebihi batas)" },
                    "source": { "type": "string", "description": "WAJIB saat upsert: sumber verifikasi (path file, commit, hasil test, atau URL)" },
                    "expected_version": { "type": "integer", "minimum": 0, "description": "Strict CAS: 0/kosong untuk entri baru; wajib cocok dengan versi aktual untuk overwrite/reaktivasi kecuali force=true" },
                    "force": { "type": "boolean", "default": false, "description": "Izinkan menimpa/reaktivasi kunci yang sudah ada tanpa expected_version" },
                    "supersedes": { "type": "array", "items": { "type": "string" }, "description": "Daftar key lama di proyek sama yang otomatis diarsipkan secara atomik dalam 1 transaksi" },
                    "ttl_secs": { "type": "integer", "minimum": 60, "description": "Opsional masa berlaku detik (ideal untuk checkpoint sementara agar tidak menumpuk)" },
                    "resource": { "type": "string", "description": "Nama resource claim untuk fencing guard (wajib bersama lease_token bila berbeda dari key)" },
                    "lease_token": { "type": "string", "description": "Fencing token dari coord_claim; ditolak 409 CAS_CONFLICT jika epoch di SQLite lebih tinggi" }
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
            if let Err(e) = caller.require_write("mem_write") {
                return ToolResult::error(e);
            }
            let input: MemWriteArgs = match serde_json::from_value(args) {
                Ok(v) => v,
                Err(e) => return ToolResult::error(format!("argumen mem_write tidak valid: {e}")),
            };
            let project = match ctx.policy.resolve_project(input.project.as_deref(), caller) {
                Ok(Some(p)) => p,
                Ok(None) => return ToolResult::error("field 'project' wajib diisi untuk mem_write"),
                Err(e) => return ToolResult::error(e),
            };
            let lease_guard = match build_lease_guard(
                input.resource.as_deref(),
                input.lease_token.as_deref(),
                &input.key,
                &caller.agent_id,
            ) {
                Ok(g) => g,
                Err(e) => return ToolResult::error(e),
            };
            let require_lease = ctx.policy.require_lease_for_writes;
            match input.action.as_str() {
                "upsert" => {
                    let effective_ttl = input.ttl_secs.or_else(|| {
                        (input.kind.trim().eq_ignore_ascii_case("checkpoint")
                            && ctx.policy.default_checkpoint_ttl_secs >= 60)
                            .then_some(ctx.policy.default_checkpoint_ttl_secs)
                    });
                    let (rec, superseded) = match ctx.memory.upsert_detailed(
                        UpsertMemory {
                            project,
                            key: input.key,
                            kind: input.kind,
                            content: input.content,
                            source: input.source,
                            updated_by: caller.agent_id.clone(),
                            expected_version: input.expected_version,
                            force: input.force,
                            supersedes: input.supersedes,
                            ttl_secs: effective_ttl,
                            lease_guard,
                            require_lease,
                        },
                        ctx.policy.max_memory_content_bytes,
                    ) {
                        Ok(r) => r,
                        Err(e) => return ToolResult::error(e),
                    };
                    let out = if superseded.is_empty() {
                        json!({ "status": "saved", "record": rec })
                    } else {
                        json!({ "status": "saved", "record": rec, "superseded": superseded })
                    };
                    ToolResult::text(serde_json::to_string(&out).unwrap_or_default())
                }
                "archive" => match ctx.memory.archive_fenced(
                    &project,
                    &input.key,
                    &caller.agent_id,
                    lease_guard.as_ref(),
                    require_lease,
                ) {
                    Ok(true) => ToolResult::text(format!(
                        "memori '{project}/{}' diarsipkan oleh '{}'",
                        input.key, caller.agent_id
                    )),
                    Ok(false) => ToolResult::text(format!(
                        "memori aktif '{project}/{}' tidak ditemukan",
                        input.key
                    )),
                    Err(e) => ToolResult::error(e),
                },
                other => ToolResult::error(format!("action '{other}' tidak didukung")),
            }
        })
    }
}

fn build_lease_guard(
    resource: Option<&str>,
    lease_token: Option<&str>,
    fallback_key: &str,
    owner: &str,
) -> Result<Option<LeaseGuard>, String> {
    let res = resource.map(str::trim).filter(|s| !s.is_empty());
    let tok = lease_token.map(str::trim).filter(|s| !s.is_empty());
    match (res, tok) {
        (Some(r), Some(t)) => Ok(Some(LeaseGuard {
            resource: r.into(),
            lease_token: t.into(),
            owner: owner.into(),
        })),
        (None, Some(t)) => Ok(Some(LeaseGuard {
            resource: fallback_key.trim().into(),
            lease_token: t.into(),
            owner: owner.into(),
        })),
        (Some(_), None) => Err("409 CAS_CONFLICT: field 'lease_token' wajib diisi ketika 'resource' disertakan".into()),
        (None, None) => Ok(None),
    }
}
