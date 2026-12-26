use crate::browser::actions::PageSession;
use crate::helpers::atomic_io::write_atomic_fenced;
use crate::helpers::auth::CallerContext;
use crate::helpers::img_opt::optimize_to_jpeg;
use crate::helpers::path_guard::{ensure_root, project_root, resolve_inside};
use crate::mcp::protocol::{ContentBlock, ToolDef, ToolResult};
use crate::mcp::registry::{AppContext, BoxFuture, Tool};
use crate::memory::lease_guard::LeaseGuard;
use pulldown_cmark::{Options, Parser, html};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Deserialize)]
struct DocRenderArgs {
    project: Option<String>,
    /// Nama berkas dasar relatif di dalam `output_dir/<project>/` (mis. `designs/proposal-ui`).
    output_name: String,
    #[serde(default = "default_format")]
    format: String,
    title: Option<String>,
    html: Option<String>,
    markdown: Option<String>,
    #[serde(default)]
    landscape: bool,
    #[serde(default = "default_true")]
    return_preview: bool,
    resource: Option<String>,
    lease_token: Option<String>,
}

fn default_format() -> String { "both".into() }
fn default_true() -> bool { true }

pub struct DocRenderTool;

impl Tool for DocRenderTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "doc_render".into(),
            description: "Render dokumen desain (input HTML/CSS penuh atau Markdown dengan tema desain bersih) menjadi PDF dan/atau PNG di dalam output_dir, sekaligus mengembalikan gambar preview agar agen dapat memverifikasi tata letak dokumen.".into(),
            input_schema: json!({
                "type": "object",
                "required": ["output_name"],
                "properties": {
                    "project": { "type": "string", "description": "Nama proyek untuk isolasi subfolder output_dir/<project> (wajib saat require_project_scope aktif kecuali sesi dikunci --project)" },
                    "output_name": { "type": "string", "description": "Nama berkas relatif tanpa ekstensi di dalam folder output proyek" },
                    "format": { "type": "string", "enum": ["pdf", "png", "both"], "default": "both" },
                    "title": { "type": "string" },
                    "html": { "type": "string", "description": "Dokumen HTML/CSS lengkap untuk desain kustom" },
                    "markdown": { "type": "string", "description": "Konten Markdown (otomatis dibungkus template desain modern)" },
                    "landscape": { "type": "boolean", "default": false },
                    "return_preview": { "type": "boolean", "default": true },
                    "resource": { "type": "string", "description": "Nama resource claim untuk fencing guard write_atomic" },
                    "lease_token": { "type": "string", "description": "Fencing token dari coord_claim; ditolak 409 CAS_CONFLICT jika epoch basi" }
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
            if let Err(e) = caller.require_write("doc_render") {
                return ToolResult::error(e);
            }
            let input: DocRenderArgs = match serde_json::from_value(args) {
                Ok(v) => v,
                Err(e) => return ToolResult::error(format!("argumen doc_render tidak valid: {e}")),
            };
            let full_html = match (&input.html, &input.markdown) {
                (Some(h), _) if !h.trim().is_empty() => h.clone(),
                (_, Some(md)) if !md.trim().is_empty() => {
                    wrap_markdown_design(input.title.as_deref().unwrap_or("Dokumen Desain"), md)
                }
                _ => return ToolResult::error("wajib mengisi salah satu dari 'html' atau 'markdown'"),
            };

            let resolved_proj = match ctx.policy.resolve_project(input.project.as_deref(), caller) {
                Ok(p) => p,
                Err(e) => return ToolResult::error(e),
            };
            let scoped_root = match &resolved_proj {
                Some(proj) => match project_root(&ctx.policy.output_dir, proj) {
                    Ok(r) => r,
                    Err(e) => return ToolResult::error(e),
                },
                None => match ensure_root(&ctx.policy.output_dir) {
                    Ok(r) => r,
                    Err(e) => return ToolResult::error(e),
                },
            };
            let base = input.output_name.trim().trim_end_matches(".pdf").trim_end_matches(".png");
            let lease_guard = match (
                input.resource.as_deref().map(str::trim).filter(|s| !s.is_empty()),
                input.lease_token.as_deref().map(str::trim).filter(|s| !s.is_empty()),
            ) {
                (Some(r), Some(t)) => Some(LeaseGuard { resource: r.into(), lease_token: t.into(), owner: caller.agent_id.clone() }),
                (None, Some(t)) => Some(LeaseGuard { resource: format!("output:{base}"), lease_token: t.into(), owner: caller.agent_id.clone() }),
                (Some(_), None) => return ToolResult::error("409 CAS_CONFLICT: field 'lease_token' wajib diisi bersama 'resource'"),
                (None, None) => None,
            };
            let out_cand = format!("output:{base}");
            let check_fence = || {
                if let Some(ref proj) = resolved_proj {
                    ctx.memory.verify_unclaimed_or_fenced(
                        proj,
                        &[base, &out_cand],
                        lease_guard.as_ref(),
                        ctx.policy.require_lease_for_writes,
                    )
                } else if ctx.policy.require_lease_for_writes {
                    Err("409 CAS_CONFLICT: project dan (resource, lease_token) wajib saat require_lease_for_writes aktif".into())
                } else {
                    Ok(())
                }
            };
            if let Err(e) = check_fence() {
                return ToolResult::error(e);
            }
            let want_pdf = matches!(input.format.as_str(), "pdf" | "both");
            let want_png = matches!(input.format.as_str(), "png" | "both");
            let pdf_path = if want_pdf {
                match resolve_inside(&scoped_root, &format!("{base}.pdf")) {
                    Ok(p) => Some(p),
                    Err(e) => return ToolResult::error(e),
                }
            } else {
                None
            };
            let png_path = if want_png {
                match resolve_inside(&scoped_root, &format!("{base}.png")) {
                    Ok(p) => Some(p),
                    Err(e) => return ToolResult::error(e),
                }
            } else {
                None
            };

            let (ws_url, _permit) = match ctx.browser.acquire_page_slot().await {
                Ok(v) => v,
                Err(e) => return ToolResult::error(e),
            };
            let timeout = Duration::from_millis(ctx.policy.action_timeout_ms);
            let mut page = match PageSession::open(&ws_url, timeout).await {
                Ok(p) => p,
                Err(e) => return ToolResult::error(e),
            };

            let (vw, vh) = if input.landscape { (1122, 794) } else { (794, 1122) };
            let rendered = async {
                page.block_network_requests().await?;
                page.set_viewport(vw, vh, false).await?;
                page.set_html(&full_html).await?;
                let pdf_bytes = if pdf_path.is_some() {
                    Some(page.print_pdf(input.landscape).await?)
                } else {
                    None
                };
                let png_bytes = if png_path.is_some() || input.return_preview {
                    Some(page.screenshot_png(true).await?)
                } else {
                    None
                };
                Ok::<_, String>((pdf_bytes, png_bytes))
            }
            .await;
            page.close().await;

            let (pdf_bytes, png_bytes) = match rendered {
                Ok(v) => v,
                Err(e) => return ToolResult::error(e),
            };

            let mut saved = Vec::new();
            if let (Some(path), Some(bytes)) = (&pdf_path, &pdf_bytes) {
                if let Err(e) = write_atomic_fenced(path, bytes, check_fence) {
                    return ToolResult::error(format!("gagal simpan PDF: {e}"));
                }
                saved.push(json!({ "type": "pdf", "path": path, "bytes": bytes.len() }));
            }
            if let (Some(path), Some(bytes)) = (&png_path, &png_bytes) {
                if let Err(e) = write_atomic_fenced(path, bytes, check_fence) {
                    return ToolResult::error(format!("gagal simpan PNG: {e}"));
                }
                saved.push(json!({ "type": "png", "path": path, "bytes": bytes.len() }));
            }

            let meta = serde_json::to_string_pretty(&json!({ "saved": saved })).unwrap_or_default();
            if input.return_preview
                && let Some(bytes) = png_bytes
                    && let Ok(opt) = optimize_to_jpeg(&bytes, ctx.policy.max_image_width, ctx.policy.jpeg_quality) {
                        return ToolResult::mixed(vec![
                            ContentBlock::Text { text: meta },
                            ContentBlock::Image { data: opt.base64_data, mime_type: opt.mime_type.into() },
                        ]);
                    }
            ToolResult::text(meta)
        })
    }
}

/// Bungkus konten Markdown menjadi dokumen HTML/CSS desain cetak yang bersih & modern.
pub fn wrap_markdown_design(title: &str, markdown: &str) -> String {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS);
    let mut body = String::new();
    html::push_html(&mut body, Parser::new_ext(markdown, opts));
    let safe_title = title.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        r#"<!doctype html><html lang="id"><head><meta charset="utf-8"><title>{safe_title}</title>
<style>
  @page {{ size: A4; margin: 16mm; }}
  body {{ font-family: system-ui, -apple-system, 'Segoe UI', Roboto, sans-serif; color: #0f172a; background: #ffffff; line-height: 1.6; max-width: 760px; margin: 0 auto; padding: 28px; }}
  h1 {{ font-size: 24px; border-bottom: 2px solid #0ea5e9; padding-bottom: 8px; margin-top: 0; color: #0c4a6e; }}
  h2 {{ font-size: 17px; margin-top: 24px; color: #1e293b; }}
  code {{ background: #f1f5f9; padding: 2px 5px; border-radius: 4px; font-size: 0.9em; }}
  pre {{ background: #0f172a; color: #e2e8f0; padding: 14px; border-radius: 8px; overflow-x: auto; }}
  pre code {{ background: transparent; color: inherit; padding: 0; }}
  table {{ width: 100%; border-collapse: collapse; margin: 14px 0; font-size: 13px; }}
  th, td {{ border: 1px solid #cbd5e1; padding: 8px 10px; text-align: left; }}
  th {{ background: #f8fafc; font-weight: 600; }}
  blockquote {{ border-left: 4px solid #0ea5e9; margin: 14px 0; padding: 6px 14px; background: #f0f9ff; color: #334155; }}
</style></head><body>{body}</body></html>"#
    )
}
