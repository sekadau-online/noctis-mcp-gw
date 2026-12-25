use crate::helpers::auth::MonitorCaller;
use crate::helpers::path_guard::validate_project_id;
use crate::mcp::registry::AppContext;
use crate::memory::portability::export_bundle_json;
use crate::memory::schema::{ExportBundle, UpsertMemory};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Debug, Deserialize)]
pub struct ReleaseClaimReq {
    pub project: String,
    pub resource: String,
}

#[derive(Debug, Deserialize)]
pub struct UpsertMemoryReq {
    pub project: String,
    pub key: String,
    pub kind: String,
    pub content: String,
    #[serde(default)]
    pub source: String,
    pub expected_version: Option<i64>,
    pub ttl_secs: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct ArchiveMemoryReq {
    pub project: String,
    pub key: String,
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
    let released = ctx.memory.claim_release(&proj, &req.resource, &caller.agent_id, true)?;
    ctx.audit.record_ctx(
        "monitor_claim_release",
        Some(&caller.agent_id),
        Some(&proj),
        &json!({ "project": proj, "resource": req.resource }),
        true,
        0,
        "claim dilepas paksa oleh admin monitor",
    );
    Ok(json!({ "released": released }))
}

pub fn search_memories(
    ctx: &AppContext,
    caller: &MonitorCaller,
    params: &HashMap<String, String>,
) -> Result<Value, String> {
    let proj = params.get("project").map(String::as_str).map(str::trim).filter(|s| !s.is_empty());
    let kind = params.get("kind").map(String::as_str).map(str::trim).filter(|s| !s.is_empty());
    let query = params.get("q").map(String::as_str).map(str::trim).filter(|s| !s.is_empty());
    let limit = params.get("limit").and_then(|s| s.parse::<usize>().ok()).unwrap_or(30).clamp(1, 30);

    if let Some(p) = proj {
        if !caller.allows_project(p) {
            return Err(format!("akses proyek '{p}' ditolak"));
        }
        let rows = ctx.memory.recall(Some(p), kind, query, limit)?;
        return Ok(json!({ "records": rows }));
    }
    let rows = ctx.memory.recall(None, kind, query, limit)?;
    let visible: Vec<_> = rows.into_iter().filter(|r| caller.allows_project(&r.project)).collect();
    Ok(json!({ "records": visible }))
}

pub fn upsert_memory(
    ctx: &AppContext,
    caller: &MonitorCaller,
    req: UpsertMemoryReq,
) -> Result<Value, String> {
    caller.require_admin("memory_upsert")?;
    let proj = validate_project_id(&req.project)?;
    if !caller.allows_project(&proj) {
        return Err(format!("akses proyek '{proj}' ditolak"));
    }
    let rec = ctx.memory.upsert(
        UpsertMemory {
            project: proj.clone(),
            key: req.key,
            kind: req.kind,
            content: req.content,
            source: req.source,
            updated_by: format!("monitor:{}", caller.agent_id),
            expected_version: req.expected_version,
            ttl_secs: req.ttl_secs,
        },
        ctx.policy.max_memory_content_bytes,
    )?;
    ctx.audit.record_ctx(
        "monitor_mem_upsert",
        Some(&caller.agent_id),
        Some(&proj),
        &json!({ "project": proj, "key": rec.key, "version": rec.version }),
        true,
        0,
        "memori diperbarui dari dashboard monitor",
    );
    Ok(json!({ "record": rec }))
}

pub fn archive_memory(
    ctx: &AppContext,
    caller: &MonitorCaller,
    req: ArchiveMemoryReq,
) -> Result<Value, String> {
    caller.require_admin("memory_archive")?;
    let proj = validate_project_id(&req.project)?;
    if !caller.allows_project(&proj) {
        return Err(format!("akses proyek '{proj}' ditolak"));
    }
    let archived = ctx.memory.archive(&proj, &req.key, &format!("monitor:{}", caller.agent_id))?;
    ctx.audit.record_ctx(
        "monitor_mem_archive",
        Some(&caller.agent_id),
        Some(&proj),
        &json!({ "project": proj, "key": req.key }),
        true,
        0,
        "memori diarsipkan dari dashboard monitor",
    );
    Ok(json!({ "archived": archived }))
}

pub fn export_memories(
    ctx: &AppContext,
    caller: &MonitorCaller,
    project: Option<&str>,
) -> Result<String, String> {
    caller.require_admin("memory_export")?;
    if let Some(p) = project
        && !caller.allows_project(p)
    {
        return Err(format!("akses proyek '{p}' ditolak"));
    }
    let raw = export_bundle_json(&ctx.memory, project)?;
    let mut bundle: ExportBundle = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    bundle.records.retain(|r| caller.allows_project(&r.project));
    serde_json::to_string_pretty(&bundle).map_err(|e| format!("gagal serialize export: {e}"))
}
