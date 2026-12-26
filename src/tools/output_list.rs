use crate::helpers::auth::CallerContext;
use crate::helpers::path_guard::{ensure_root, project_root, resolve_inside};
use crate::mcp::protocol::{ToolDef, ToolResult};
use crate::mcp::registry::{AppContext, BoxFuture, Tool};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

#[derive(Deserialize)]
struct OutputListArgs {
    project: Option<String>,
    #[serde(default = "default_action")]
    action: String,
    path: Option<String>,
}

fn default_action() -> String { "list".into() }

pub struct OutputListTool;

impl Tool for OutputListTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "output_list".into(),
            description: "Daftar atau hapus artefak hasil render di dalam output_dir yang diizinkan (terbatas path_guard).".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Nama proyek untuk isolasi subfolder output_dir/<project>" },
                    "action": { "type": "string", "enum": ["list", "delete"], "default": "list" },
                    "path": { "type": "string", "description": "Path relatif di dalam folder output proyek (wajib saat action='delete')" }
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
            let input: OutputListArgs = match serde_json::from_value(args) {
                Ok(v) => v,
                Err(e) => return ToolResult::error(format!("argumen output_list tidak valid: {e}")),
            };
            let root = match ctx.policy.resolve_project(input.project.as_deref(), caller) {
                Ok(Some(proj)) => match project_root(&ctx.policy.output_dir, &proj) {
                    Ok(r) => r,
                    Err(e) => return ToolResult::error(e),
                },
                Ok(None) => match ensure_root(&ctx.policy.output_dir) {
                    Ok(r) => r,
                    Err(e) => return ToolResult::error(e),
                },
                Err(e) => return ToolResult::error(e),
            };
            match input.action.as_str() {
                "list" => {
                    let mut files = Vec::new();
                    collect_files(&root, &root, &mut files);
                    files.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
                    let max_bytes = ctx.policy.max_text_bytes.saturating_sub(256).max(512);
                    let (mut kept, mut used, mut omitted) = (Vec::new(), 64usize, 0usize);
                    for f in files {
                        let sz = serde_json::to_string(&f).map(|s| s.len() + 1).unwrap_or(0);
                        if !kept.is_empty() && used + sz > max_bytes {
                            omitted += 1;
                            continue;
                        }
                        used += sz;
                        kept.push(f);
                    }
                    let payload = if omitted > 0 {
                        json!({ "output_dir": root, "truncated": true, "omitted": omitted, "files": kept })
                    } else {
                        json!({ "output_dir": root, "files": kept })
                    };
                    ToolResult::text(serde_json::to_string(&payload).unwrap_or_default())
                }
                "delete" => {
                    if let Err(e) = caller.require_write("output_list:delete") {
                        return ToolResult::error(e);
                    }
                    let Some(rel) = input.path.as_deref() else {
                        return ToolResult::error("field 'path' wajib diisi untuk action='delete'");
                    };
                    let target = match resolve_inside(&root, rel) {
                        Ok(p) => p,
                        Err(e) => return ToolResult::error(e),
                    };
                    if !target.is_file() {
                        return ToolResult::error(format!("berkas '{rel}' tidak ditemukan"));
                    }
                    if let Err(e) = std::fs::remove_file(&target) {
                        return ToolResult::error(format!("gagal hapus berkas: {e}"));
                    }
                    ToolResult::text(format!("berkas '{rel}' berhasil dihapus"))
                }
                other => ToolResult::error(format!("action '{other}' tidak didukung")),
            }
        })
    }
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<Value>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_files(root, &p, out);
        } else if let Ok(meta) = entry.metadata() {
            let rel = p.strip_prefix(root).unwrap_or(&p).to_string_lossy().to_string();
            out.push(json!({ "path": rel, "bytes": meta.len() }));
        }
    }
}
