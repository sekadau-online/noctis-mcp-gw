use crate::browser::actions::PageSession;
use crate::browser::input::PageAction;
use crate::helpers::auth::CallerContext;
use crate::helpers::url_guard::validate_url;
use crate::mcp::protocol::{ContentBlock, ToolDef, ToolResult};
use crate::mcp::registry::{AppContext, BoxFuture, Tool};
use crate::tools::qa_common::{capture_compact, format_diagnostics, read_layout_metrics, viewport_preset};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Deserialize)]
struct QaViewportsArgs {
    url: String,
    #[serde(default = "default_wait_ms")]
    wait_ms: u64,
    #[serde(default)]
    actions: Vec<PageAction>,
}

fn default_wait_ms() -> u64 { 400 }

pub struct QaViewportsTool;

impl Tool for QaViewportsTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "qa_compare_viewports".into(),
            description: "Uji 1 URL lokal sekaligus pada Desktop (1280×800) dan Mobile (390×844) dalam 1 panggilan hemat token: cek horizontal overflow, console/network error, dan kembalikan 2 screenshot terkompresi.".into(),
            input_schema: json!({
                "type": "object",
                "required": ["url"],
                "properties": {
                    "url": { "type": "string" },
                    "wait_ms": { "type": "integer", "minimum": 0, "maximum": 10000, "default": 400 },
                    "actions": { "type": "array", "items": { "type": "object" } }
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
            let input: QaViewportsArgs = match serde_json::from_value(args) {
                Ok(v) => v,
                Err(e) => return ToolResult::error(format!("argumen qa_compare_viewports tidak valid: {e}")),
            };
            if input.actions.iter().any(|a| a.is_mutating())
                && let Err(e) = caller.require_write("qa_compare_viewports:click/type") {
                    return ToolResult::error(e);
                }
            let url = match validate_url(&input.url, &ctx.policy) {
                Ok(u) => u,
                Err(e) => return ToolResult::error(e),
            };
            if input.actions.len() > ctx.policy.max_actions_per_call {
                return ToolResult::error("jumlah aksi melebihi batas policy");
            }
            let (ws_url, _permit) = match ctx.browser.acquire_page_slot().await {
                Ok(v) => v,
                Err(e) => return ToolResult::error(e),
            };
            let timeout = Duration::from_millis(ctx.policy.action_timeout_ms);
            let mut reports = Vec::new();
            let mut images = Vec::new();

            for preset_name in ["desktop", "mobile"] {
                let vp = viewport_preset(preset_name, None, None);
                let mut page = match PageSession::open(&ws_url, timeout).await {
                    Ok(p) => p,
                    Err(e) => return ToolResult::error(e),
                };
                let res = async {
                    page.set_viewport(vp.width, vp.height, vp.mobile).await?;
                    page.navigate(url.as_str(), input.wait_ms).await?;
                    page.run_actions(&input.actions).await?;
                    let layout = read_layout_metrics(&mut page).await;
                    let img = capture_compact(&mut page, &ctx.policy, false, None).await?;
                    Ok::<_, String>((layout, img, page.diagnostics().clone()))
                }
                .await;
                page.close().await;
                let (layout, img, diag) = match res {
                    Ok(v) => v,
                    Err(e) => return ToolResult::error(format!("[{preset_name}] {e}")),
                };
                reports.push(json!({
                    "viewport": { "preset": vp.label, "width": vp.width, "height": vp.height },
                    "layout": layout,
                    "diagnostics": format_diagnostics(&diag),
                    "screenshot_bytes": img.raw_bytes
                }));
                images.push(img);
            }

            let mut blocks = vec![ContentBlock::Text {
                text: serde_json::to_string_pretty(&json!({ "url": url.as_str(), "viewports": reports }))
                    .unwrap_or_default(),
            }];
            for img in images {
                blocks.push(ContentBlock::Image {
                    data: img.base64_data,
                    mime_type: img.mime_type.into(),
                });
            }
            ToolResult::mixed(blocks)
        })
    }
}
