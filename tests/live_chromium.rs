use noctis_mcp_gw::helpers::auth::CallerContext;
use noctis_mcp_gw::mcp::protocol::JsonRpcRequest;
use noctis_mcp_gw::mcp::registry::AppContext;
use noctis_mcp_gw::mcp::server::handle_request;
use noctis_mcp_gw::policy::Policy;
use noctis_mcp_gw::tools::build_registry;
use serde_json::json;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn spawn_fixture_server() -> (String, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let ssrf_hits = Arc::new(AtomicUsize::new(0));
    let ssrf_ref = Arc::clone(&ssrf_hits);
    let html = r#"<!doctype html><html><head><title>Noctis QA Test</title>
<style>body{margin:0;background:#0b101b;color:#e2e8f0;font-family:sans-serif;padding:24px;}
#chart-box{width:320px;height:140px;background:#111827;border:2px solid #34d399;padding:12px;}
button{background:#10b981;color:#0b101b;border:0;padding:10px 16px;border-radius:8px;font-weight:bold;}</style>
</head><body onkeydown="if(event.key==='Escape')document.getElementById('out').textContent='ESCAPED'">
<div id="chart-box"><h1>Chart QA Live</h1><button id="btn" onclick="document.getElementById('out').textContent='CLICKED'">Klik</button>
<div id="out">IDLE</div></div><script>console.error('sample-test-error');</script></body></html>"#;

    let handle = tokio::spawn(async move {
        for _ in 0..8 {
            let Ok((mut sock, _)) = listener.accept().await else { break };
            let body = html.to_string();
            let hits = Arc::clone(&ssrf_ref);
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req_str = String::from_utf8_lossy(&buf[..n]);
                if req_str.contains("/ssrf-probe") {
                    hits.fetch_add(1, Ordering::SeqCst);
                }
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });
    (format!("http://{addr}/"), ssrf_hits, handle)
}

#[tokio::test]
async fn live_qa_inspect_and_doc_render_with_chromium() {
    let pol = Policy::default();
    if !pol.chromium_bin.exists() {
        eprintln!("skipping live Chromium test: {} tidak ditemukan", pol.chromium_bin.display());
        return;
    }

    let tmp_out = std::env::temp_dir().join(format!("noctis_live_test_{}", std::process::id()));
    let policy = Policy {
        output_dir: tmp_out.clone(),
        audit_log: Some(tmp_out.join("audit.jsonl")),
        allow_all_local_ports: true,
        ..pol
    };
    let ctx = AppContext::new(policy);
    let reg = build_registry();
    let caller = CallerContext::local_stdio("qa-runner");

    let (url, ssrf_hits, server_handle) = spawn_fixture_server().await;

    // 1. Uji live qa_inspect: localStorage + click + press_key Escape + clip_selector (#chart-box).
    let qa = handle_request(
        JsonRpcRequest {
            jsonrpc: Some("2.0".into()),
            id: Some(json!(10)),
            method: "tools/call".into(),
            params: json!({
                "name": "qa_inspect",
                "arguments": {
                    "url": url,
                    "viewport": "desktop",
                    "clip_selector": "#chart-box",
                    "local_storage": { "demo_flag": "yes" },
                    "actions": [
                        { "type": "click", "selector": "#btn" },
                        { "type": "press_key", "key": "Escape" }
                    ],
                    "eval_js": "document.getElementById('out').textContent + '|' + localStorage.getItem('demo_flag')"
                }
            }),
        },
        &reg,
        &ctx,
        &caller,
    )
    .await
    .unwrap();
    let res = qa.result.unwrap();
    assert_ne!(res.get("isError"), Some(&json!(true)), "qa_inspect error: {res}");
    let blocks = res["content"].as_array().unwrap();
    assert_eq!(blocks.len(), 2, "harus mengembalikan ringkasan teks + 1 screenshot JPEG terpotong");
    let text = blocks[0]["text"].as_str().unwrap();
    assert!(text.contains("ESCAPED|yes"), "press_key Escape + localStorage harus bekerja: {text}");
    assert!(text.contains("sample-test-error"), "console.error harus tertangkap: {text}");
    let qa_json: serde_json::Value = serde_json::from_str(text).expect("ringkasan qa_inspect wajib JSON valid");
    assert_eq!(qa_json["screenshot"]["clipped"], json!("#chart-box"), "metadata clip_selector harus tercatat");
    assert_eq!(blocks[1]["type"], "image");
    assert_eq!(blocks[1]["mimeType"], "image/jpeg");
    assert!(blocks[1]["data"].as_str().unwrap().len() > 200);

    // 2. Uji doc_render: HTML dengan <img src="http://.../ssrf-probe"> -> PDF + PNG valid,
    //    DAN request SSRF wajib diblokir (ssrf_hits == 0).
    let ssrf_url = format!("{url}ssrf-probe");
    let doc = handle_request(
        JsonRpcRequest {
            jsonrpc: Some("2.0".into()),
            id: Some(json!(11)),
            method: "tools/call".into(),
            params: json!({
                "name": "doc_render",
                "arguments": {
                    "project": "qa-live-test",
                    "output_name": "spec/desain-awal",
                    "html": format!("<!doctype html><html><body><h1>Spesifikasi</h1><img src=\"{ssrf_url}\"/></body></html>")
                }
            }),
        },
        &reg,
        &ctx,
        &caller,
    )
    .await
    .unwrap();
    let doc_res = doc.result.unwrap();
    assert_ne!(doc_res.get("isError"), Some(&json!(true)), "doc_render error: {doc_res}");
    assert_eq!(ssrf_hits.load(Ordering::SeqCst), 0, "doc_render harus memblokir request jaringan (anti-SSRF)");
    let pdf_bytes = std::fs::read(tmp_out.join("qa-live-test/spec/desain-awal.pdf")).unwrap();
    assert!(pdf_bytes.starts_with(b"%PDF-"), "PDF hasil render harus valid");
    assert!(tmp_out.join("qa-live-test/spec/desain-awal.png").exists(), "PNG hasil render harus tersimpan");

    // 3. Uji output_list melihat berkas hasil render dalam isolasi project.
    let listed = handle_request(
        JsonRpcRequest {
            jsonrpc: Some("2.0".into()),
            id: Some(json!(12)),
            method: "tools/call".into(),
            params: json!({ "name": "output_list", "arguments": { "project": "qa-live-test", "action": "list" } }),
        },
        &reg,
        &ctx,
        &caller,
    )
    .await
    .unwrap();
    let list_txt = listed.result.unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(list_txt.contains("spec/desain-awal.pdf"));

    ctx.browser.shutdown().await;
    server_handle.abort();
    let _ = std::fs::remove_dir_all(&tmp_out);
}
