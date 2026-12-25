use std::fs;
use std::path::Path;

const FALLBACK_HTML: &str = r#"<!doctype html>
<html lang="id"><head><meta charset="utf-8"><title>noctis-mcp-gw monitor</title>
<link rel="stylesheet" href="/monitor/assets/app.css"></head>
<body><main style="font-family:system-ui;max-width:560px;margin:64px auto;padding:24px;background:#111827;color:#e5e7eb;border-radius:12px">
<h2>Dashboard Svelte belum dibuild</h2>
<p>Jalankan <code>cd dashboard &amp;&amp; npm ci &amp;&amp; npm run build</code> lalu compile ulang Rust binary.</p>
</main><script type="module" src="/monitor/assets/app.js"></script></body></html>"#;

fn main() {
    println!("cargo:rerun-if-changed=dashboard/dist/index.html");
    println!("cargo:rerun-if-changed=dashboard/dist/assets/app.js");
    println!("cargo:rerun-if-changed=dashboard/dist/assets/app.css");

    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR wajib ada");
    let out = Path::new(&out_dir);

    copy_or_fallback(
        Path::new("dashboard/dist/index.html"),
        &out.join("dashboard_index.html"),
        FALLBACK_HTML.as_bytes(),
    );
    copy_or_fallback(
        Path::new("dashboard/dist/assets/app.js"),
        &out.join("dashboard_app.js"),
        b"/* dashboard belum dibuild */\n",
    );
    copy_or_fallback(
        Path::new("dashboard/dist/assets/app.css"),
        &out.join("dashboard_app.css"),
        b"body{margin:0;background:#0b1020;color:#e5e7eb;}\n",
    );
}

fn copy_or_fallback(src: &Path, dst: &Path, fallback: &[u8]) {
    if let Ok(bytes) = fs::read(src) {
        fs::write(dst, bytes).expect("gagal salin aset dashboard");
    } else {
        fs::write(dst, fallback).expect("gagal tulis fallback aset dashboard");
    }
}
