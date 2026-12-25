use crate::helpers::auth::MonitorCaller;
use crate::monitor::alerts::notify_alert_async;
use crate::monitor::audit_read::{MonitorFilter, audit_fingerprint};
use crate::monitor::metrics::build_overview;
use crate::monitor::state::MonitorRuntime;
use serde_json::json;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;

const MAX_STREAM_LIFETIME: Duration = Duration::from_secs(30 * 60);
const POLL_TICK: Duration = Duration::from_millis(900);
const PING_EVERY: Duration = Duration::from_secs(15);

/// Alirkan update monitor real-time melalui Server-Sent Events (`GET /api/monitor/stream`).
/// Hanya mengirim payload saat `audit.jsonl`, `memory.db`, atau status browser berubah.
pub async fn serve_sse_stream(
    stream: &mut TcpStream,
    rt: &MonitorRuntime,
    caller: &MonitorCaller,
    filter: MonitorFilter,
) -> Result<(), String> {
    let headers = concat!(
        "HTTP/1.1 200 OK\r\n",
        "Content-Type: text/event-stream; charset=utf-8\r\n",
        "Cache-Control: no-cache, no-store\r\n",
        "Connection: keep-alive\r\n",
        "X-Accel-Buffering: no\r\n",
        "X-Content-Type-Options: nosniff\r\n\r\n"
    );
    stream.write_all(headers.as_bytes()).await.map_err(|e| e.to_string())?;
    stream.flush().await.map_err(|e| e.to_string())?;

    let started = Instant::now();
    let mut last_ping = Instant::now();
    let mut last_fp = None;

    loop {
        let ctx = rt.current_ctx();
        let running = ctx.browser.is_running().await;
        let mem_st = ctx.memory.stats_if_exists();
        let audit_fp = audit_fingerprint(ctx.audit.path());
        let fp = (
            audit_fp,
            mem_st.active,
            mem_st.archived,
            mem_st.active_claims,
            running,
            ctx.browser.available_slots(),
        );

        if last_fp.as_ref() != Some(&fp) {
            let ov = build_overview(&ctx, caller, &filter, running);
            if ov.err_calls >= ctx.policy.alert_error_threshold {
                notify_alert_async(
                    ctx.policy.alert_webhook_url.as_deref(),
                    "error_spike",
                    format!(
                        "Terdeteksi {} error ({:.1}%) pada stream monitor",
                        ov.err_calls, ov.error_rate_pct
                    ),
                    json!({ "err_calls": ov.err_calls, "total_calls": ov.total_calls }),
                );
            }
            let payload = serde_json::to_string(&ov).unwrap_or_default();
            let frame = format!("event: overview\ndata: {payload}\n\n");
            if stream.write_all(frame.as_bytes()).await.is_err() || stream.flush().await.is_err() {
                break;
            }
            last_fp = Some(fp);
            last_ping = Instant::now();
        } else if last_ping.elapsed() >= PING_EVERY {
            if stream.write_all(b": ping\n\n").await.is_err() || stream.flush().await.is_err() {
                break;
            }
            last_ping = Instant::now();
        }

        if started.elapsed() >= MAX_STREAM_LIFETIME {
            break;
        }
        tokio::time::sleep(POLL_TICK).await;
    }
    Ok(())
}
