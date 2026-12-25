use noctis_mcp_gw::helpers::audit::AuditLogger;
use noctis_mcp_gw::helpers::auth::{MonitorRole, MonitorTokenEntry, sha256_hex};
use noctis_mcp_gw::mcp::registry::AppContext;
use noctis_mcp_gw::monitor::audit_read::read_audit_events;
use noctis_mcp_gw::monitor::server::serve_dashboard_listener;
use noctis_mcp_gw::policy::Policy;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

#[test]
fn audit_cache_handles_incremental_append_and_rotation() {
    let dir = std::env::temp_dir().join(format!("noctis_cache_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let log_path = dir.join("audit.jsonl");

    // 1. Append awal + baca cache pertama
    let logger = AuditLogger::new(Some(log_path.clone()), 1024);
    logger.record_ctx("mem_recall", Some("agent-1"), Some("proj-a"), &json!({"i": 1}), true, 5, "first");
    let ev1 = read_audit_events(Some(&log_path));
    assert_eq!(ev1.len(), 1);
    assert_eq!(ev1[0].tool, "mem_recall");

    // 2. Append baris baru -> harus terambil lewat fast path delta offset
    logger.record_ctx("qa_inspect", Some("agent-2"), Some("proj-b"), &json!({"i": 2}), false, 42, "second");
    let ev2 = read_audit_events(Some(&log_path));
    assert_eq!(ev2.len(), 2);
    assert_eq!(ev2[1].tool, "qa_inspect");
    assert!(!ev2[1].ok);

    // 3. Paksa rotasi log (> 1024 byte) -> cache wajib invalidasi & tetap baca .1 + file baru
    for i in 0..16 {
        logger.record_ctx(
            "coord_claim",
            Some("agent-1"),
            Some("proj-a"),
            &json!({"i": i, "pad": "x".repeat(80)}),
            true,
            1,
            "rot",
        );
    }
    let rot_path = dir.join("audit.jsonl.1");
    assert!(rot_path.exists());
    let expected_total = std::fs::read_to_string(&rot_path).unwrap().lines().count()
        + std::fs::read_to_string(&log_path).unwrap().lines().count();
    let ev3 = read_audit_events(Some(&log_path));
    assert_eq!(ev3.len(), expected_total, "cache wajib sinkron tepat dengan .1 + file aktif setelah rotasi");
    assert!(ev3.len() >= 6);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn sse_stream_enforces_auth_and_pushes_live_audit_updates() {
    let base = std::env::temp_dir().join(format!("noctis_sse_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);

    let tok = "sse-admin-secret";
    let policy = Policy {
        output_dir: base.join("out"),
        memory_db: base.join("mem.db"),
        audit_log: Some(base.join("audit.jsonl")),
        monitor_tokens: vec![MonitorTokenEntry {
            agent_id: "ops".into(),
            token_sha256: sha256_hex(tok),
            role: MonitorRole::Admin,
            allowed_projects: vec!["*".into()],
        }],
        ..Policy::default()
    };

    let ctx = AppContext::new(policy);
    let audit = ctx.audit.clone();
    audit.record_ctx("gw_status", Some("agy-main"), Some("proj-1"), &json!({}), true, 2, "initial");

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let srv = tokio::spawn(async move {
        let _ = serve_dashboard_listener(listener, ctx).await;
    });

    // 1. Tanpa auth -> 401
    let mut s_unauth = TcpStream::connect(&addr).await.unwrap();
    s_unauth
        .write_all(format!("GET /api/monitor/stream HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut r_unauth = BufReader::new(s_unauth);
    let mut status_line = String::new();
    r_unauth.read_line(&mut status_line).await.unwrap();
    assert!(status_line.contains("401"), "SSE tanpa token wajib 401: {status_line}");

    // 2. Dengan Bearer auth -> terima header text/event-stream + event: overview awal + event live baru!
    let mut s = TcpStream::connect(&addr).await.unwrap();
    s.write_all(
        format!(
            "GET /api/monitor/stream?range_mins=0 HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {tok}\r\n\r\n"
        )
        .as_bytes(),
    )
    .await
    .unwrap();

    let mut reader = BufReader::new(s);
    let mut headers = String::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        if line == "\r\n" || line.is_empty() {
            break;
        }
        headers.push_str(&line);
    }
    assert!(headers.contains("200 OK"), "SSE harus 200 OK: {headers}");
    assert!(headers.contains("text/event-stream"), "SSE wajib text/event-stream: {headers}");

    let first_data = read_next_sse_data(&mut reader).await;
    let v1: Value = serde_json::from_str(&first_data).unwrap();
    assert_eq!(v1["total_calls"], json!(1));

    // Tulis event audit baru -> SSE wajib dorong update secara otomatis (< 3 detik)
    audit.record_ctx("mem_write", Some("agy-main"), Some("proj-2"), &json!({"project":"proj-2"}), true, 7, "live-push");
    let second_data = read_next_sse_data(&mut reader).await;
    let v2: Value = serde_json::from_str(&second_data).unwrap();
    assert_eq!(v2["total_calls"], json!(2));

    srv.abort();
    let _ = std::fs::remove_dir_all(&base);
}

async fn read_next_sse_data(reader: &mut BufReader<TcpStream>) -> String {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let mut line = String::new();
            let n = reader.read_line(&mut line).await.unwrap();
            assert!(n > 0, "SSE stream terputus sebelum menerima data");
            if let Some(rest) = line.strip_prefix("data: ") {
                return rest.trim().to_string();
            }
        }
    })
    .await
    .expect("timeout menunggu event SSE")
}
