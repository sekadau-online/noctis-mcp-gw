use crate::helpers::auth::MonitorCaller;
use crate::helpers::path_guard::{project_root, resolve_inside, validate_project_id};
use crate::mcp::registry::AppContext;
use serde::Serialize;
use serde_json::{Value, json};
use std::path::Path;
use std::time::UNIX_EPOCH;

const MAX_PREVIEW_BYTES: u64 = 10 * 1024 * 1024;

#[derive(Debug, Serialize)]
pub struct OutputItem {
    pub project: String,
    pub path: String,
    pub size_bytes: u64,
    pub modified_ms: u64,
    pub mime: &'static str,
}

pub fn list_outputs(
    ctx: &AppContext,
    caller: &MonitorCaller,
    project_filter: Option<&str>,
) -> Result<Value, String> {
    let base = &ctx.policy.output_dir;
    if !base.exists() {
        return Ok(json!({ "files": [] }));
    }
    let mut out = Vec::new();
    let entries = std::fs::read_dir(base).map_err(|e| format!("gagal baca output_dir: {e}"))?;
    for ent in entries.flatten() {
        let p = ent.path();
        if !p.is_dir() { continue; }
        let proj = ent.file_name().to_string_lossy().to_string();
        if validate_project_id(&proj).is_err() || !caller.allows_project(&proj) {
            continue;
        }
        if project_filter.is_some_and(|f| f != proj) {
            continue;
        }
        walk_outputs(&p, &p, &proj, &mut out);
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.modified_ms));
    out.truncate(200);
    Ok(json!({ "files": out }))
}

pub fn read_output_file(
    ctx: &AppContext,
    caller: &MonitorCaller,
    project: &str,
    rel: &str,
) -> Result<(Vec<u8>, &'static str), String> {
    let proj = validate_project_id(project)?;
    if !caller.allows_project(&proj) {
        return Err(format!("akses proyek '{proj}' ditolak"));
    }
    let root = project_root(&ctx.policy.output_dir, &proj)?;
    let target = resolve_inside(&root, rel)?;
    let meta = std::fs::metadata(&target).map_err(|_| "berkas tidak ditemukan".to_string())?;
    if !meta.is_file() || meta.len() > MAX_PREVIEW_BYTES {
        return Err("berkas tidak valid atau melebihi batas preview 10 MB".into());
    }
    let bytes = std::fs::read(&target).map_err(|e| format!("gagal baca berkas: {e}"))?;
    Ok((bytes, mime_for_path(&target)))
}

fn walk_outputs(root: &Path, dir: &Path, proj: &str, out: &mut Vec<OutputItem>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for ent in rd.flatten() {
        let p = ent.path();
        if p.is_dir() {
            walk_outputs(root, &p, proj, out);
        } else if p.is_file()
            && let Ok(meta) = ent.metadata()
            && let Ok(rel) = p.strip_prefix(root)
        {
            let modified_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            out.push(OutputItem {
                project: proj.to_string(),
                path: rel.to_string_lossy().replace('\\', "/"),
                size_bytes: meta.len(),
                modified_ms,
                mime: mime_for_path(&p),
            });
        }
    }
}

fn mime_for_path(p: &Path) -> &'static str {
    match p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "html" | "htm" | "md" | "txt" | "log" => "text/plain; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        _ => "application/octet-stream",
    }
}
