use crate::mcp::http_codec::send_bytes_with_headers;
use tokio::net::TcpStream;

const INDEX_HTML: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/dashboard_index.html"));
const APP_JS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/dashboard_app.js"));
const APP_CSS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/dashboard_app.css"));

pub const MONITOR_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

const FAVICON_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><rect width="32" height="32" rx="7" fill="#0a0f1d"/><path d="M8 22V10l8 12V10m8 0v12" stroke="#38bdf8" stroke-width="3" fill="none" stroke-linecap="round" stroke-linejoin="round"/></svg>"##;

pub const SECURITY_HEADERS: &[(&str, &str)] = &[
    ("Content-Security-Policy", MONITOR_CSP),
    ("X-Frame-Options", "DENY"),
    ("X-Content-Type-Options", "nosniff"),
    ("Referrer-Policy", "no-referrer"),
    ("Cache-Control", "no-store"),
];

pub async fn serve_dashboard_asset(stream: &mut TcpStream, clean_path: &str) -> Result<bool, String> {
    let (body, ct) = match clean_path {
        "/" | "/monitor" | "/monitor/" => (INDEX_HTML, "text/html; charset=utf-8"),
        "/monitor/assets/app.js" | "/assets/app.js" => (APP_JS, "application/javascript; charset=utf-8"),
        "/monitor/assets/app.css" | "/assets/app.css" => (APP_CSS, "text/css; charset=utf-8"),
        "/favicon.ico" | "/monitor/favicon.svg" => (FAVICON_SVG, "image/svg+xml"),
        _ => return Ok(false),
    };
    send_bytes_with_headers(stream, 200, "OK", ct, SECURITY_HEADERS, body).await?;
    Ok(true)
}
