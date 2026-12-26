use crate::browser::cdp::{CdpClient, PageDiagnostics};
use crate::browser::input::{PageAction, run_page_actions};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Duration;

/// Sesi satu tab browser terisolasi yang dipakai bersama oleh `qa_*` dan `doc_render`.
pub struct PageSession {
    cdp: CdpClient,
    target_id: String,
    session_id: String,
    timeout: Duration,
}

impl PageSession {
    pub async fn open(ws_url: &str, timeout: Duration) -> Result<Self, String> {
        let mut cdp = CdpClient::connect(ws_url).await?;
        let created = cdp
            .call(None, "Target.createTarget", json!({ "url": "about:blank" }), timeout)
            .await?;
        let target_id = created["targetId"]
            .as_str()
            .ok_or_else(|| "Target.createTarget tanpa targetId".to_string())?
            .to_string();
        let attached = cdp
            .call(
                None,
                "Target.attachToTarget",
                json!({ "targetId": target_id, "flatten": true }),
                timeout,
            )
            .await?;
        let session_id = attached["sessionId"]
            .as_str()
            .ok_or_else(|| "Target.attachToTarget tanpa sessionId".to_string())?
            .to_string();

        let mut sess = Self { cdp, target_id, session_id, timeout };
        for domain in ["Page.enable", "Runtime.enable", "Log.enable", "Network.enable"] {
            let _ = sess.raw_call(domain, json!({})).await;
        }
        Ok(sess)
    }

    pub(crate) async fn raw_call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let sid = self.session_id.clone();
        self.cdp.call(Some(&sid), method, params, self.timeout).await
    }

    pub(crate) async fn drain(&mut self, dur: Duration) {
        self.cdp.drain_events(dur).await;
    }

    pub async fn set_viewport(&mut self, width: u32, height: u32, mobile: bool) -> Result<(), String> {
        self.raw_call(
            "Emulation.setDeviceMetricsOverride",
            json!({ "width": width, "height": height, "deviceScaleFactor": 1, "mobile": mobile }),
        )
        .await?;
        Ok(())
    }

    pub async fn set_extra_headers(&mut self, headers: &BTreeMap<String, String>) -> Result<(), String> {
        if headers.is_empty() {
            return Ok(());
        }
        self.raw_call("Network.setExtraHTTPHeaders", json!({ "headers": headers }))
            .await?;
        Ok(())
    }

    /// Tanamkan `localStorage` pada origin aktif sebelum muat ulang (ideal untuk token dev lokal).
    pub async fn seed_local_storage(
        &mut self,
        items: &BTreeMap<String, String>,
        url: &str,
        wait_ms: u64,
    ) -> Result<(), String> {
        if items.is_empty() {
            return Ok(());
        }
        let entries = serde_json::to_string(items).unwrap_or_else(|_| "{}".into());
        let js = format!(
            "(() => {{ const m = {entries}; for (const [k,v] of Object.entries(m)) localStorage.setItem(k, v); return true; }})()"
        );
        self.eval_value(&js).await?;
        self.navigate(url, wait_ms).await
    }

    pub async fn navigate(&mut self, url: &str, wait_ms: u64) -> Result<(), String> {
        self.raw_call("Page.navigate", json!({ "url": url })).await?;
        self.wait_ready(self.timeout).await?;
        if wait_ms > 0 {
            self.cdp.drain_events(Duration::from_millis(wait_ms.min(10_000))).await;
        }
        Ok(())
    }

    /// Blokir semua request jaringan (http/https/ws/file) untuk rendering offline anti-SSRF di `doc_render`.
    pub async fn block_network_requests(&mut self) -> Result<(), String> {
        self.raw_call(
            "Network.setBlockedURLs",
            json!({ "urls": ["http://*", "https://*", "ws://*", "wss://*", "ftp://*", "file://*"] }),
        )
        .await?;
        Ok(())
    }

    pub async fn set_html(&mut self, html: &str) -> Result<(), String> {
        let tree = self.raw_call("Page.getFrameTree", json!({})).await?;
        let frame_id = tree.pointer("/frameTree/frame/id").and_then(Value::as_str).unwrap_or("");
        self.raw_call("Page.setDocumentContent", json!({ "frameId": frame_id, "html": html })).await?;
        self.cdp.drain_events(Duration::from_millis(200)).await;
        Ok(())
    }

    async fn wait_ready(&mut self, max_wait: Duration) -> Result<(), String> {
        let deadline = tokio::time::Instant::now() + max_wait;
        while tokio::time::Instant::now() < deadline {
            if let Ok(v) = self.eval_value("document.readyState").await
                && matches!(v.as_str(), Some("interactive" | "complete")) {
                    self.cdp.drain_events(Duration::from_millis(150)).await;
                    return Ok(());
                }
            self.cdp.drain_events(Duration::from_millis(80)).await;
        }
        Ok(())
    }

    pub async fn run_actions(&mut self, actions: &[PageAction]) -> Result<(), String> {
        run_page_actions(self, actions).await
    }

    pub async fn eval_value(&mut self, expr: &str) -> Result<Value, String> {
        let res = self
            .raw_call(
                "Runtime.evaluate",
                json!({ "expression": expr, "returnByValue": true, "awaitPromise": true }),
            )
            .await?;
        if let Some(exc) = res.get("exceptionDetails") {
            return Err(format!("JS exception: {exc}"));
        }
        Ok(res.pointer("/result/value").cloned().unwrap_or(Value::Null))
    }

    pub async fn screenshot_png(&mut self, full_page: bool) -> Result<Vec<u8>, String> {
        let res = self
            .raw_call(
                "Page.captureScreenshot",
                json!({ "format": "png", "captureBeyondViewport": full_page }),
            )
            .await?;
        let b64 = res["data"].as_str().ok_or_else(|| "screenshot kosong".to_string())?;
        STANDARD.decode(b64).map_err(|e| format!("gagal decode screenshot base64: {e}"))
    }

    /// Screenshot terpotong tepat pada bounding-box satu elemen CSS (lebih tajam & lebih hemat token).
    pub async fn screenshot_element_png(&mut self, selector: &str) -> Result<Vec<u8>, String> {
        let sel = serde_json::to_string(selector).map_err(|e| e.to_string())?;
        let rect = self
            .eval_value(&format!(
                "(() => {{ const el = document.querySelector({sel}); if (!el) return null; el.scrollIntoView({{block:'center'}}); const r = el.getBoundingClientRect(); return {{ x: Math.max(0, r.left + window.scrollX), y: Math.max(0, r.top + window.scrollY), width: r.width, height: r.height }}; }})()"
            ))
            .await?;
        let Some(obj) = rect.as_object() else {
            return Err(format!("elemen clip_selector '{selector}' tidak ditemukan"));
        };
        let w = obj.get("width").and_then(Value::as_f64).unwrap_or(0.0);
        let h = obj.get("height").and_then(Value::as_f64).unwrap_or(0.0);
        if w < 1.0 || h < 1.0 {
            return Err(format!("elemen clip_selector '{selector}' memiliki ukuran 0px"));
        }
        let x = obj.get("x").and_then(Value::as_f64).unwrap_or(0.0);
        let y = obj.get("y").and_then(Value::as_f64).unwrap_or(0.0);
        let res = self
            .raw_call(
                "Page.captureScreenshot",
                json!({
                    "format": "png",
                    "captureBeyondViewport": true,
                    "clip": { "x": x, "y": y, "width": w, "height": h, "scale": 1 }
                }),
            )
            .await?;
        let b64 = res["data"].as_str().ok_or_else(|| "screenshot elemen kosong".to_string())?;
        STANDARD.decode(b64).map_err(|e| format!("gagal decode screenshot base64: {e}"))
    }

    pub async fn print_pdf(&mut self, landscape: bool) -> Result<Vec<u8>, String> {
        let res = self
            .raw_call(
                "Page.printToPDF",
                json!({
                    "printBackground": true,
                    "landscape": landscape,
                    "preferCSSPageSize": true,
                    "marginTop": 0.4,
                    "marginBottom": 0.4,
                    "marginLeft": 0.4,
                    "marginRight": 0.4
                }),
            )
            .await?;
        let b64 = res["data"].as_str().ok_or_else(|| "PDF kosong".to_string())?;
        STANDARD.decode(b64).map_err(|e| format!("gagal decode PDF base64: {e}"))
    }

    pub fn diagnostics(&self) -> &PageDiagnostics {
        &self.cdp.diag
    }

    pub async fn close(mut self) {
        let tid = self.target_id.clone();
        let _ = self.cdp.call(None, "Target.closeTarget", json!({ "targetId": tid }), Duration::from_secs(3)).await;
    }
}
