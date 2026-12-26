use noctis_mcp_gw::helpers::auth::CallerContext;
use noctis_mcp_gw::map_sync::{MAX_SOURCE_LINES, render_map, scan_sources};
use noctis_mcp_gw::mcp::protocol::JsonRpcRequest;
use noctis_mcp_gw::mcp::registry::AppContext;
use noctis_mcp_gw::mcp::server::handle_request;
use noctis_mcp_gw::policy::Policy;
use noctis_mcp_gw::tools::build_registry;
use serde_json::json;
use std::path::Path;

#[test]
fn no_godfile_in_src() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let modules = scan_sources(root).expect("scan_sources harus berhasil");
    assert!(!modules.is_empty());
    let offenders: Vec<String> = modules
        .iter()
        .filter(|m| m.lines > MAX_SOURCE_LINES)
        .map(|m| format!("{} ({} baris > {})", m.rel_path, m.lines, MAX_SOURCE_LINES))
        .collect();
    assert!(
        offenders.is_empty(),
        "Godfile terdeteksi! Pecah modul berikut:\n{}",
        offenders.join("\n")
    );
}

#[test]
fn map_md_is_always_in_sync() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let expected = render_map(root).expect("render_map harus berhasil");
    let actual = std::fs::read_to_string(root.join("MAP.md"))
        .expect("MAP.md harus ada; jalankan `cargo run -- --sync-map`");
    assert_eq!(
        actual, expected,
        "MAP.md tertinggal dari kode! Jalankan `cargo run -- --sync-map`"
    );
}

#[tokio::test]
async fn mcp_handshake_and_tools_list_work() {
    let ctx = AppContext::new(Policy::default());
    let reg = build_registry();
    let caller = CallerContext::local_stdio("test-agent");

    let init = handle_request(
        JsonRpcRequest {
            jsonrpc: Some("2.0".into()),
            id: Some(json!(1)),
            method: "initialize".into(),
            params: json!({}),
        },
        &reg,
        &ctx,
        &caller,
    )
    .await
    .expect("initialize harus dibalas");
    assert!(init.error.is_none());

    let list = handle_request(
        JsonRpcRequest {
            jsonrpc: Some("2.0".into()),
            id: Some(json!(2)),
            method: "tools/list".into(),
            params: json!({}),
        },
        &reg,
        &ctx,
        &caller,
    )
    .await
    .expect("tools/list harus dibalas");
    let tools = list.result.unwrap()["tools"].as_array().unwrap().clone();
    assert_eq!(tools.len(), 8, "harus tepat 8 tool makro hemat token");

    let blocked = handle_request(
        JsonRpcRequest {
            jsonrpc: Some("2.0".into()),
            id: Some(json!(3)),
            method: "tools/call".into(),
            params: json!({
                "name": "qa_inspect",
                "arguments": { "url": "https://example.com" }
            }),
        },
        &reg,
        &ctx,
        &caller,
    )
    .await
    .unwrap();
    assert_eq!(blocked.result.unwrap()["isError"], json!(true));
}

#[tokio::test]
async fn mcp_memory_cas_and_multi_project_isolation() {
    let db = std::env::temp_dir().join(format!("noctis_mcp_mem_{}.db", std::process::id()));
    let _ = std::fs::remove_file(&db);
    let ctx = AppContext::new(Policy { memory_db: db.clone(), audit_log: None, ..Policy::default() });
    let reg = build_registry();
    let caller = CallerContext::local_stdio("agent-a");

    let saved = handle_request(
        JsonRpcRequest {
            jsonrpc: Some("2.0".into()),
            id: Some(json!(20)),
            method: "tools/call".into(),
            params: json!({
                "name": "mem_write",
                "arguments": {
                    "project": "noctis-mcp-gw",
                    "key": "stack-choice",
                    "kind": "decision",
                    "content": "Pakai Rust + CDP langsung + SQLite FTS5 untuk memori konteks lokal",
                    "source": "README.md",
                    "expected_version": 0
                }
            }),
        },
        &reg,
        &ctx,
        &caller,
    )
    .await
    .unwrap();
    assert_ne!(saved.result.unwrap().get("isError"), Some(&json!(true)));

    // CAS mismatch harus ditolak
    let conflict = handle_request(
        JsonRpcRequest {
            jsonrpc: Some("2.0".into()),
            id: Some(json!(201)),
            method: "tools/call".into(),
            params: json!({
                "name": "mem_write",
                "arguments": {
                    "project": "noctis-mcp-gw",
                    "key": "stack-choice",
                    "content": "timpaan basi",
                    "source": "README.md",
                    "expected_version": 99
                }
            }),
        },
        &reg,
        &ctx,
        &caller,
    )
    .await
    .unwrap();
    assert_eq!(conflict.result.unwrap()["isError"], json!(true));

    let recalled = handle_request(
        JsonRpcRequest {
            jsonrpc: Some("2.0".into()),
            id: Some(json!(21)),
            method: "tools/call".into(),
            params: json!({
                "name": "mem_recall",
                "arguments": { "project": "noctis-mcp-gw", "query": "SQLite FTS5" }
            }),
        },
        &reg,
        &ctx,
        &caller,
    )
    .await
    .unwrap();
    let txt = recalled.result.unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(txt.contains("stack-choice") && txt.contains("memori konteks lokal"));

    let no_proj = handle_request(
        JsonRpcRequest {
            jsonrpc: Some("2.0".into()),
            id: Some(json!(22)),
            method: "tools/call".into(),
            params: json!({ "name": "mem_recall", "arguments": { "query": "SQLite" } }),
        },
        &reg,
        &ctx,
        &caller,
    )
    .await
    .unwrap();
    assert_eq!(no_proj.result.unwrap()["isError"], json!(true));

    let tmp_out = std::env::temp_dir().join(format!("noctis_iso_out_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_out);
    std::fs::create_dir_all(tmp_out.join("proj-a")).unwrap();
    std::fs::write(tmp_out.join("proj-a/secret.pdf"), b"%PDF-1.4").unwrap();
    let iso_ctx = AppContext::new(Policy {
        output_dir: tmp_out.clone(),
        memory_db: db.clone(),
        audit_log: None,
        ..Policy::default()
    });
    let list_b = handle_request(
        JsonRpcRequest {
            jsonrpc: Some("2.0".into()),
            id: Some(json!(23)),
            method: "tools/call".into(),
            params: json!({ "name": "output_list", "arguments": { "project": "proj-b", "action": "list" } }),
        },
        &reg,
        &iso_ctx,
        &caller,
    )
    .await
    .unwrap();
    let list_b_txt = list_b.result.unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(!list_b_txt.contains("secret.pdf"));

    let _ = std::fs::remove_dir_all(&tmp_out);
    let _ = std::fs::remove_file(&db);
}
