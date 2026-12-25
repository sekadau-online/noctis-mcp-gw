use crate::browser::actions::PageSession;
use crate::browser::cdp::PageDiagnostics;
use crate::helpers::img_opt::{OptimizedImage, optimize_to_jpeg};
use crate::helpers::text_budget::dedupe_lines;
use crate::policy::Policy;
use serde_json::{Value, json};

/// Dimensi viewport standar untuk pengujian visual cepat.
#[derive(Debug, Clone, Copy)]
pub struct Viewport {
    pub label: &'static str,
    pub width: u32,
    pub height: u32,
    pub mobile: bool,
}

pub fn viewport_preset(name: &str, custom_w: Option<u32>, custom_h: Option<u32>) -> Viewport {
    let base = match name {
        "mobile" => Viewport { label: "mobile", width: 390, height: 844, mobile: true },
        "tablet" => Viewport { label: "tablet", width: 768, height: 1024, mobile: true },
        _ => Viewport { label: "desktop", width: 1280, height: 800, mobile: false },
    };
    Viewport {
        width: custom_w.unwrap_or(base.width).clamp(320, 2560),
        height: custom_h.unwrap_or(base.height).clamp(320, 2560),
        ..base
    }
}

/// Baca ringkasan layout halaman (judul, ukuran konten, dan apakah ada horizontal overflow).
pub async fn read_layout_metrics(page: &mut PageSession) -> Value {
    let js = r#"(() => ({
        title: document.title || '',
        url: location.href,
        scrollWidth: document.documentElement.scrollWidth,
        clientWidth: document.documentElement.clientWidth,
        scrollHeight: document.documentElement.scrollHeight,
        horizontalOverflowPx: Math.max(0, document.documentElement.scrollWidth - document.documentElement.clientWidth)
    }))()"#;
    page.eval_value(js).await.unwrap_or_else(|_| json!({}))
}

/// Format laporan diagnostik (console error, uncaught exception, failed network) secara padat.
pub fn format_diagnostics(diag: &PageDiagnostics) -> Value {
    json!({
        "console_errors": dedupe_lines(&diag.console_errors, 15, 220),
        "page_exceptions": dedupe_lines(&diag.page_exceptions, 10, 220),
        "failed_requests": dedupe_lines(&diag.failed_requests, 15, 220),
    })
}

/// Ambil screenshot (halaman penuh / viewport / clip satu elemen CSS) lalu kompres ke JPEG hemat token.
pub async fn capture_compact(
    page: &mut PageSession,
    policy: &Policy,
    full_page: bool,
    clip_selector: Option<&str>,
) -> Result<OptimizedImage, String> {
    let png = match clip_selector.map(str::trim).filter(|s| !s.is_empty()) {
        Some(sel) => page.screenshot_element_png(sel).await?,
        None => page.screenshot_png(full_page).await?,
    };
    optimize_to_jpeg(&png, policy.max_image_width, policy.jpeg_quality)
}
