use crate::mcp::http_codec::{read_http_request, send_json};
use crate::mcp::http_server::is_allowed_origin;
use crate::mcp::registry::AppContext;
use crate::monitor::routes::handle_monitor_request;
use crate::monitor::state::{MonitorRuntime, is_loopback_bind};
use serde_json::json;
use std::path::PathBuf;
use tokio::net::TcpListener;

/// Jalankan dashboard monitor standalone (`--dashboard` atau `--setup`).
/// Bila `monitor_tokens` kosong pada bind loopback, otomatis masuk ke First-Run Setup Wizard.
pub async fn run_dashboard(
    bind_addr: &str,
    ctx: AppContext,
    policy_path: Option<PathBuf>,
    quick_setup: bool,
) -> Result<(), String> {
    let needs_setup = ctx.policy.monitor_tokens.is_empty();
    if needs_setup && !is_loopback_bind(bind_addr) {
        return Err(
            "mode --dashboard tanpa monitor_tokens ditolak di non-loopback (fail-closed): gunakan 127.0.0.1:<PORT> untuk First-Run Setup atau isi monitor_tokens di policy.json"
                .into(),
        );
    }
    let (rt, setup_code) = MonitorRuntime::from_context(ctx, policy_path, quick_setup);
    let init_ctx = rt.current_ctx();
    init_ctx.memory.spawn_auto_purge(init_ctx.policy.auto_purge_interval_secs);
    let listener = TcpListener::bind(bind_addr)
        .await
        .map_err(|e| format!("gagal bind dashboard di {bind_addr}: {e}"))?;

    if needs_setup {
        eprintln!("noctis-mcp-gw First-Run Setup aktif di http://{bind_addr}/monitor");
        if let Some(code) = setup_code {
            eprintln!("Kode Setup (1x pakai): {code}");
        } else {
            eprintln!("Mode Quick-Setup lokal (127.0.0.1) aktif — membuka browser untuk instalasi tanpa kode.");
            if std::env::var("NOCTIS_NO_BROWSER").is_err() {
                crate::monitor::service::open_browser(&format!("http://{bind_addr}/monitor"));
            }
        }
    } else {
        eprintln!(
            "noctis-mcp-gw monitor aktif di http://{bind_addr}/monitor (monitor_tokens={})",
            rt.current_ctx().policy.monitor_tokens.len()
        );
    }

    tokio::select! {
        res = serve_dashboard_runtime(listener, rt.clone()) => res?,
        _ = tokio::signal::ctrl_c() => {
            eprintln!("dashboard monitor berhenti...");
        }
    }
    rt.current_ctx().browser.shutdown().await;
    Ok(())
}

/// Kompatibilitas helper untuk integration test yang hanya meneruskan `AppContext`.
pub async fn serve_dashboard_listener(listener: TcpListener, ctx: AppContext) -> Result<(), String> {
    let (rt, _) = MonitorRuntime::from_context(ctx, None, false);
    serve_dashboard_runtime(listener, rt).await
}

/// Loop accept koneksi dashboard berbasis `MonitorRuntime` (mendukung hot-reload & setup wizard).
pub async fn serve_dashboard_runtime(listener: TcpListener, rt: MonitorRuntime) -> Result<(), String> {
    loop {
        let (mut stream, _) = listener.accept().await.map_err(|e| format!("accept error: {e}"))?;
        let runtime = rt.clone();
        tokio::spawn(async move {
            let Ok(Some(req)) = read_http_request(&mut stream).await else { return };
            let clean = req.path.split('?').next().unwrap_or(&req.path).to_string();
            let ctx = runtime.current_ctx();
            if let Some(ref orig) = req.origin_header
                && !is_allowed_origin(orig, &ctx.policy.allowed_hosts)
            {
                let _ = send_json(&mut stream, 403, "Forbidden", r#"{"error":"Origin tidak diizinkan"}"#).await;
                return;
            }
            if req.method == "GET" && clean == "/health" {
                let p = json!({
                    "ok": true,
                    "gateway": env!("CARGO_PKG_NAME"),
                    "version": env!("CARGO_PKG_VERSION"),
                    "setup_required": runtime.needs_setup()
                });
                let _ = send_json(&mut stream, 200, "OK", &p.to_string()).await;
                return;
            }
            if matches!(handle_monitor_request(&mut stream, &req, &clean, &runtime).await, Ok(false)) {
                let _ = send_json(&mut stream, 404, "Not Found", r#"{"error":"endpoint tidak ditemukan"}"#).await;
            }
        });
    }
}
