use noctis_mcp_gw::helpers::auth::{AgentRole, TokenPolicyEntry, sha256_hex};
use noctis_mcp_gw::mcp::http_server::serve_listener;
use noctis_mcp_gw::mcp::registry::AppContext;
use noctis_mcp_gw::policy::Policy;
use noctis_mcp_gw::tools::build_registry;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

async fn http_call_raw(
    addr: &str,
    method: &str,
    path: &str,
    token: Option<&str>,
    extra_hdr: &str,
    body: &str,
) -> (u16, String, String) {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let auth = token
        .map(|t| format!("Authorization: Bearer {t}\r\n"))
        .unwrap_or_default();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\n{auth}{extra_hdr}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    let text = String::from_utf8_lossy(&raw).to_string();
    let status: u16 = text
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let (hdrs, body_out) = text
        .split_once("\r\n\r\n")
        .map(|(h, b)| (h.to_string(), b.to_string()))
        .unwrap_or_default();
    (status, hdrs, body_out)
}

async fn http_call(addr: &str, method: &str, path: &str, token: Option<&str>, body: &str) -> (u16, String) {
    let (code, _, body) = http_call_raw(addr, method, path, token, "", body).await;
    (code, body)
}

#[tokio::test]
async fn http_daemon_enforces_bearer_auth_roles_and_multi_agent_claims() {
    let db = std::env::temp_dir().join(format!("noctis_http_test_{}.db", std::process::id()));
    let _ = std::fs::remove_file(&db);

    let tok_a = "secret-agent-a";
    let tok_b = "secret-agent-b";
    let tok_ro = "secret-reader";

    let policy = Policy {
        memory_db: db.clone(),
        audit_log: None,
        http_rpm_per_agent: 8,
        auth_tokens: vec![
            TokenPolicyEntry {
                agent_id: "agent-a".into(),
                token_sha256: sha256_hex(tok_a),
                role: AgentRole::Write,
                allowed_projects: vec!["proj-1".into()],
            },
            TokenPolicyEntry {
                agent_id: "agent-b".into(),
                token_sha256: sha256_hex(tok_b),
                role: AgentRole::Write,
                allowed_projects: vec!["proj-1".into()],
            },
            TokenPolicyEntry {
                agent_id: "reader-bot".into(),
                token_sha256: sha256_hex(tok_ro),
                role: AgentRole::Read,
                allowed_projects: vec!["proj-1".into()],
            },
        ],
        ..Policy::default()
    };

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let reg = Arc::new(build_registry());
    let ctx = AppContext::new(policy);
    let srv = tokio::spawn(async move {
        let _ = serve_listener(listener, reg, ctx).await;
    });

    // 1. /health terbuka tanpa token
    let (code, body) = http_call(&addr, "GET", "/health", None, "").await;
    assert_eq!(code, 200);
    assert!(body.contains("noctis-mcp-gw"));

    // 2. Tanpa token / token salah -> 401
    let ping_req = json!({"jsonrpc":"2.0","id":1,"method":"ping","params":{}}).to_string();
    let (code, _) = http_call(&addr, "POST", "/mcp", None, &ping_req).await;
    assert_eq!(code, 401);
    let (code, _) = http_call(&addr, "POST", "/mcp", Some("wrong"), &ping_req).await;
    assert_eq!(code, 401);

    // 3. Agent A meng-claim resource; owner dipaksa 'agent-a' meski mencoba spoof 'owner':'admin'
    let claim_a = json!({
        "jsonrpc":"2.0","id":2,"method":"tools/call",
        "params":{"name":"coord_claim","arguments":{
            "action":"acquire","project":"proj-1","resource":"src/chart-lite.ts","owner":"admin","purpose":"edit chart"
        }}
    }).to_string();
    let (code, body) = http_call(&addr, "POST", "/mcp", Some(tok_a), &claim_a).await;
    assert_eq!(code, 200);
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_ne!(v["result"]["isError"], json!(true));
    let claim_out: Value = serde_json::from_str(v["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(claim_out["claim"]["owner"], json!("agent-a"));

    // 4. Agent B mencoba claim resource yang sama -> ditolak anti-race!
    let claim_b = json!({
        "jsonrpc":"2.0","id":3,"method":"tools/call",
        "params":{"name":"coord_claim","arguments":{
            "action":"acquire","project":"proj-1","resource":"src/chart-lite.ts","purpose":"timpa"
        }}
    }).to_string();
    let (code, body) = http_call(&addr, "POST", "/mcp", Some(tok_b), &claim_b).await;
    assert_eq!(code, 200);
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["result"]["isError"], json!(true));
    assert!(v["result"]["content"][0]["text"].as_str().unwrap().contains("agent-a"));

    // 5. Reader bot (role=read) ditolak saat mem_write, tapi boleh coord_claim list
    let ro_write = json!({
        "jsonrpc":"2.0","id":4,"method":"tools/call",
        "params":{"name":"mem_write","arguments":{
            "project":"proj-1","key":"x","content":"forbidden"
        }}
    }).to_string();
    let (_, body) = http_call(&addr, "POST", "/mcp", Some(tok_ro), &ro_write).await;
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["result"]["isError"], json!(true));

    // 6. Agent A mencoba akses proj-2 yang tidak masuk allowed_projects -> ditolak
    let bad_proj = json!({
        "jsonrpc":"2.0","id":5,"method":"tools/call",
        "params":{"name":"mem_recall","arguments":{"project":"proj-2"}}
    }).to_string();
    let (_, body) = http_call(&addr, "POST", "/mcp", Some(tok_a), &bad_proj).await;
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["result"]["isError"], json!(true));

    // 7. Reader bot (role=read) ditolak saat qa_inspect menyertakan aksi mutasi (click/eval_js)
    let ro_click = json!({
        "jsonrpc":"2.0","id":6,"method":"tools/call",
        "params":{"name":"qa_inspect","arguments":{
            "url":"http://localhost:5173","actions":[{"type":"click","selector":"#btn"}]
        }}
    }).to_string();
    let (_, body) = http_call(&addr, "POST", "/mcp", Some(tok_ro), &ro_click).await;
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["result"]["isError"], json!(true));

    // 8. Transfer-Encoding: chunked diterima normal oleh /mcp
    let mut s = TcpStream::connect(&addr).await.unwrap();
    let p = ping_req.as_bytes();
    let chunked = format!(
        "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {tok_a}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{}\r\n0\r\n\r\n",
        p.len(),
        ping_req
    );
    s.write_all(chunked.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).await.unwrap();
    let chunked_resp = String::from_utf8_lossy(&raw);
    assert!(chunked_resp.starts_with("HTTP/1.1 200 OK"), "chunked harus sukses: {chunked_resp}");

    // 9. Proteksi DNS-rebinding: Origin eksternal -> 403 Forbidden
    let (code, _, _) = http_call_raw(
        &addr,
        "POST",
        "/mcp",
        Some(tok_b),
        "Origin: https://evil.example\r\n",
        &ping_req,
    )
    .await;
    assert_eq!(code, 403, "Origin eksternal harus ditolak 403");

    // 10. Streamable HTTP Mcp-Session-Id pada initialize + claim terikat sesi + DELETE /mcp auto-release
    let init_req = json!({"jsonrpc":"2.0","id":7,"method":"initialize","params":{}}).to_string();
    let (code, hdrs, _) = http_call_raw(&addr, "POST", "/mcp", Some(tok_b), "", &init_req).await;
    assert_eq!(code, 200);
    let sid = hdrs
        .lines()
        .find_map(|l| l.strip_prefix("Mcp-Session-Id: "))
        .expect("initialize harus mengembalikan header Mcp-Session-Id");
    assert_eq!(sid.len(), 32);

    let sess_claim = json!({
        "jsonrpc":"2.0","id":8,"method":"tools/call",
        "params":{"name":"coord_claim","arguments":{
            "action":"acquire","project":"proj-1","resource":"src/sess-bound.ts","purpose":"session test"
        }}
    }).to_string();
    let (code, _, body) = http_call_raw(&addr, "POST", "/mcp", Some(tok_b), &format!("Mcp-Session-Id: {sid}\r\n"), &sess_claim).await;
    assert_eq!(code, 200);
    assert_ne!(serde_json::from_str::<Value>(&body).unwrap()["result"]["isError"], json!(true));

    let (del_code, _, _) = http_call_raw(
        &addr,
        "DELETE",
        "/mcp",
        Some(tok_b),
        &format!("Mcp-Session-Id: {sid}\r\n"),
        "",
    )
    .await;
    assert_eq!(del_code, 204);

    // Session yang sudah dihapus harus mengembalikan 404 saat dipakai ulang, dan claim-nya otomatis dilepas!
    let (stale_code, _, _) = http_call_raw(
        &addr,
        "POST",
        "/mcp",
        Some(tok_b),
        &format!("Mcp-Session-Id: {sid}\r\n"),
        &ping_req,
    )
    .await;
    assert_eq!(stale_code, 404, "Mcp-Session-Id yang sudah di-DELETE wajib ditolak 404");

    // Agent A kini bisa meng-claim src/sess-bound.ts karena otomatis dilepas saat DELETE /mcp
    let takeover = json!({
        "jsonrpc":"2.0","id":9,"method":"tools/call",
        "params":{"name":"coord_claim","arguments":{
            "action":"acquire","project":"proj-1","resource":"src/sess-bound.ts","purpose":"after delete"
        }}
    }).to_string();
    let (_, body) = http_call(&addr, "POST", "/mcp", Some(tok_a), &takeover).await;
    assert_ne!(serde_json::from_str::<Value>(&body).unwrap()["result"]["isError"], json!(true));

    // 11. Rate-limit per-agent (http_rpm_per_agent=8): banjir request agent-a harus kena HTTP 429,
    //     sedangkan agent-b tetap 200 OK.
    let mut hit_429 = false;
    for _ in 0..10 {
        let (c, _) = http_call(&addr, "POST", "/mcp", Some(tok_a), &ping_req).await;
        if c == 429 {
            hit_429 = true;
            break;
        }
    }
    assert!(hit_429, "agent-a harus terkena HTTP 429 saat melebihi rpm");
    let (code_b, _) = http_call(&addr, "POST", "/mcp", Some(tok_b), &ping_req).await;
    assert_eq!(code_b, 200, "kuota agent-b tidak boleh ikut terblokir");

    srv.abort();
    let _ = std::fs::remove_file(&db);
}
