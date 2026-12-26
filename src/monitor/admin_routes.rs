use crate::helpers::auth::MonitorCaller;
use crate::mcp::http_codec::{ParsedHttpRequest, send_json, send_json_with_headers};
use crate::monitor::alerts::{AlertConfigReq, admin_save_alert_config, admin_test_alert};
use crate::monitor::assets::SECURITY_HEADERS;
use crate::monitor::auth_routes::{send_api, send_parsed};
use crate::monitor::service::{install_service, schedule_restart, uninstall_service};
use crate::monitor::setup_flow::{
    AdminInitReq, AdminRegisterAgyReq, admin_register_agy, admin_run_init, admin_setup_status,
    resolved_policy_path,
};
use crate::monitor::setup_tokens::{
    AdminAddMcpTokenReq, AdminAddTokenReq, AdminDeleteTokenReq, ToggleUpdateReq,
    admin_add_mcp_token, admin_add_token, admin_delete_mcp_token, admin_delete_token,
    admin_toggle_update,
};
use crate::monitor::state::MonitorRuntime;
use crate::monitor::updater::{apply_update, check_update, rollback_update};
use serde::Deserialize;
use serde_json::json;
use tokio::net::TcpStream;

#[derive(Deserialize)]
struct InstallServiceReq {
    bind_addr: Option<String>,
}

/// Router khusus aksi sistem, setup, token MCP, alert webhook, service OS, & self-update (khusus admin).
pub async fn handle_admin_system_route(
    stream: &mut TcpStream,
    req: &ParsedHttpRequest,
    clean_path: &str,
    rt: &MonitorRuntime,
    caller: &MonitorCaller,
) -> Result<bool, String> {
    let ctx = rt.current_ctx();
    match (req.method.as_str(), clean_path) {
        ("GET", "/api/monitor/setup/status") => {
            send_api(stream, admin_setup_status(rt, caller)).await?;
        }
        ("POST", "/api/monitor/setup/init") => {
            send_parsed::<AdminInitReq, _>(stream, &req.body, |r| {
                admin_run_init(rt, caller, r)
            })
            .await?;
        }
        ("POST", "/api/monitor/setup/register-agy") => {
            send_parsed::<AdminRegisterAgyReq, _>(stream, &req.body, |r| {
                admin_register_agy(rt, caller, r)
            })
            .await?;
        }
        ("POST", "/api/monitor/setup/tokens/add") => {
            send_parsed::<AdminAddTokenReq, _>(stream, &req.body, |r| {
                admin_add_token(rt, caller, r)
            })
            .await?;
        }
        ("POST", "/api/monitor/setup/tokens/delete") => {
            send_parsed::<AdminDeleteTokenReq, _>(stream, &req.body, |r| {
                admin_delete_token(rt, caller, r)
            })
            .await?;
        }
        ("POST", "/api/monitor/setup/mcp-tokens/add") => {
            send_parsed::<AdminAddMcpTokenReq, _>(stream, &req.body, |r| {
                admin_add_mcp_token(rt, caller, r)
            })
            .await?;
        }
        ("POST", "/api/monitor/setup/mcp-tokens/delete") => {
            send_parsed::<AdminDeleteTokenReq, _>(stream, &req.body, |r| {
                admin_delete_mcp_token(rt, caller, r)
            })
            .await?;
        }
        ("POST", "/api/monitor/setup/update-toggle") => {
            send_parsed::<ToggleUpdateReq, _>(stream, &req.body, |r| {
                admin_toggle_update(rt, caller, r)
            })
            .await?;
        }
        ("POST", "/api/monitor/alerts/config") => {
            send_parsed::<AlertConfigReq, _>(stream, &req.body, |r| {
                admin_save_alert_config(rt, caller, r)
            })
            .await?;
        }
        ("POST", "/api/monitor/alerts/test") => {
            send_api(stream, admin_test_alert(rt, caller).await).await?;
        }
        ("POST", "/api/monitor/service/install") => {
            let bind = serde_json::from_slice::<InstallServiceReq>(&req.body)
                .ok()
                .and_then(|r| r.bind_addr)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "127.0.0.1:8788".into());
            let res = caller
                .require_admin("service_install")
                .and_then(|_| install_service(&resolved_policy_path(rt), &bind));
            send_api(stream, res).await?;
        }
        ("POST", "/api/monitor/service/uninstall") => {
            let res = caller
                .require_admin("service_uninstall")
                .and_then(|_| uninstall_service());
            send_api(stream, res).await?;
        }
        ("POST", "/api/monitor/restart") => match caller.require_admin("daemon_restart") {
            Ok(()) => {
                ctx.audit.record_ctx(
                    "monitor_restart",
                    Some(&caller.agent_id),
                    None,
                    &json!({}),
                    true,
                    0,
                    "restart daemon dipicu dari UI",
                );
                send_json_with_headers(
                    stream,
                    200,
                    "OK",
                    SECURITY_HEADERS,
                    r#"{"ok":true,"message":"Daemon sedang restart..."}"#,
                )
                .await?;
                schedule_restart(ctx);
            }
            Err(e) => {
                send_json(stream, 403, "Forbidden", &json!({ "error": e }).to_string()).await?;
            }
        },
        ("GET", "/api/monitor/update/check") => match caller.require_admin("update_check") {
            Ok(()) => send_api(stream, check_update(&ctx.policy).await.map(|v| json!(v))).await?,
            Err(e) => {
                send_json(stream, 403, "Forbidden", &json!({ "error": e }).to_string()).await?;
            }
        },
        ("POST", "/api/monitor/update/apply") => {
            send_api(stream, apply_update(&ctx, caller).await.map(|v| json!(v))).await?;
        }
        ("POST", "/api/monitor/update/rollback") => {
            let res = rollback_update(&ctx, caller).map(|m| json!({ "message": m }));
            send_api(stream, res).await?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}
