use crate::browser::actions::PageSession;
use crate::browser::input::PageAction;
use crate::helpers::auth::CallerContext;
use crate::helpers::text_budget::truncate_json_value;
use crate::helpers::url_guard::validate_url;
use crate::mcp::protocol::{ContentBlock, ToolDef, ToolResult};
use crate::mcp::registry::{AppContext, BoxFuture, Tool};
use crate::tools::qa_common::{capture_compact, format_diagnostics, read_layout_metrics, viewport_preset};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Duration;

#[derive(Deserialize)]
struct QaInspectArgs {
    url: String,
    #[serde(default = "default_viewport")]
    viewport: String,
    width: Option<u32>,
    height: Option<u32>,
    #[serde(default = "default_wait_ms")]
    wait_ms: u64,
    #[serde(default)]
    actions: Vec<PageAction>,
    #[serde(default)]
    full_page: bool,
    clip_selector: Option<String>,
    #[serde(default = "default_true")]
    screenshot: bool,
    eval_js: Option<String>,
    #[serde(default)]
    extra_headers: BTreeMap<String, String>,
    #[serde(default)]
    local_storage: BTreeMap<String, String>,
}

fn default_viewport() -> String { "desktop".into() }
fn default_wait_ms() -> u64 { 400 }
fn default_true() -> bool { true }

pub struct QaInspectTool;

impl Tool for QaInspectTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "qa_inspect".into(),
            description: "Buka URL lokal yang diizinkan, jalankan aksi UI opsional (wait/click/hover/type/press_key/scroll), dukung clip_selector untuk screenshot presisi 1 elemen (mis. #chart-canvas), extra_headers & local_storage dev, serta tangkap console & network error.".into(),
            input_schema: json!({
                "type": "object",
                "required": ["url"],
                "properties": {
                    "url": { "type": "string", "description": "URL lokal dalam allowlist (mis. http://localhost:5173)" },
                    "viewport": { "type": "string", "enum": ["desktop", "mobile", "tablet"], "default": "desktop" },
                    "width": { "type": "integer", "minimum": 320, "maximum": 2560 },
                    "height": { "type": "integer", "minimum": 320, "maximum": 2560 },
                    "wait_ms": { "type": "integer", "minimum": 0, "maximum": 10000, "default": 400 },
                    "full_page": { "type": "boolean", "default": false },
                    "clip_selector": { "type": "string", "description": "Selector CSS opsional untuk memotong screenshot tepat pada 1 elemen (lebih tajam & hemat token)" },
                    "screenshot": { "type": "boolean", "default": true },
                    "eval_js": { "type": "string", "description": "Ekspresi JS ringkas opsional untuk membaca state/DOM (wajib role write)" },
                    "extra_headers": { "type": "object", "description": "Header HTTP tambahan opsional untuk dev lokal (teredaksi di audit log)" },
                    "local_storage": { "type": "object", "description": "Key-value localStorage opsional untuk origin lokal (mis. token dev, teredaksi di audit log)" },
                    "actions": {
                        "type": "array",
                        "items": { "type": "object" },
                        "description": "Urutan aksi: wait_ms, wait_selector, click, hover, type, press_key, scroll"
                    }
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
            let input: QaInspectArgs = match serde_json::from_value(args) {
                Ok(v) => v,
                Err(e) => return ToolResult::error(format!("argumen qa_inspect tidak valid: {e}")),
            };
            if input.actions.iter().any(|a| a.is_mutating())
                && let Err(e) = caller.require_write("qa_inspect:click/type/press_key") {
                    return ToolResult::error(e);
                }
            if (input.eval_js.as_deref().is_some_and(|s| !s.trim().is_empty())
                || !input.extra_headers.is_empty()
                || !input.local_storage.is_empty())
                && let Err(e) = caller.require_write("qa_inspect:eval_js/headers/storage") {
                    return ToolResult::error(e);
                }
            let url = match validate_url(&input.url, &ctx.policy) {
                Ok(u) => u,
                Err(e) => return ToolResult::error(e),
            };
            if input.actions.len() > ctx.policy.max_actions_per_call {
                return ToolResult::error(format!(
                    "jumlah aksi ({}) melebihi batas policy ({})",
                    input.actions.len(),
                    ctx.policy.max_actions_per_call
                ));
            }
            let (ws_url, _permit) = match ctx.browser.acquire_page_slot().await {
                Ok(v) => v,
                Err(e) => return ToolResult::error(e),
            };
            let timeout = Duration::from_millis(ctx.policy.action_timeout_ms);
            let mut page = match PageSession::open(&ws_url, timeout).await {
                Ok(p) => p,
                Err(e) => return ToolResult::error(e),
            };

            let vp = viewport_preset(&input.viewport, input.width, input.height);
            let run_res = async {
                page.set_viewport(vp.width, vp.height, vp.mobile).await?;
                page.set_extra_headers(&input.extra_headers).await?;
                page.navigate(url.as_str(), input.wait_ms).await?;
                page.seed_local_storage(&input.local_storage, url.as_str(), input.wait_ms).await?;
                page.run_actions(&input.actions).await?;
                let layout = read_layout_metrics(&mut page).await;
                let eval_out = match input.eval_js.as_deref() {
                    Some(expr) if !expr.trim().is_empty() => Some(page.eval_value(expr).await?),
                    _ => None,
                };
                let image = if input.screenshot {
                    Some(
                        capture_compact(&mut page, &ctx.policy, input.full_page, input.clip_selector.as_deref())
                            .await?,
                    )
                } else {
                    None
                };
                Ok::<_, String>((layout, eval_out, image, page.diagnostics().clone()))
            }
            .await;

            page.close().await;
            let (layout, eval_out, image, diag) = match run_res {
                Ok(v) => v,
                Err(e) => return ToolResult::error(e),
            };

            let mut summary = json!({
                "viewport": { "preset": vp.label, "width": vp.width, "height": vp.height },
                "layout": layout,
                "diagnostics": format_diagnostics(&diag),
            });
            if let Some(ev) = eval_out {
                let eval_budget = (ctx.policy.max_text_bytes / 2).max(512);
                summary["eval"] = truncate_json_value(ev, eval_budget);
            }
            if let Some(img) = image {
                summary["screenshot"] = json!({
                    "mime": img.mime_type,
                    "width": img.width,
                    "height": img.height,
                    "bytes": img.raw_bytes,
                    "clipped": input.clip_selector
                });
                ToolResult::mixed(vec![
                    ContentBlock::Text {
                        text: serde_json::to_string(&summary).unwrap_or_default(),
                    },
                    ContentBlock::Image { data: img.base64_data, mime_type: img.mime_type.into() },
                ])
            } else {
                ToolResult::text(serde_json::to_string(&summary).unwrap_or_default())
            }
        })
    }
}
