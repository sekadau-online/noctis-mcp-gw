use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};

type WsStream = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Ringkasan event error yang tertangkap selama sesi halaman berlangsung.
#[derive(Debug, Default, Clone)]
pub struct PageDiagnostics {
    pub console_errors: Vec<String>,
    pub page_exceptions: Vec<String>,
    pub failed_requests: Vec<String>,
}

/// Klien CDP JSON-RPC ringan langsung di atas WebSocket Chromium.
pub struct CdpClient {
    ws: WsStream,
    next_id: u64,
    pub diag: PageDiagnostics,
}

impl CdpClient {
    pub async fn connect(ws_url: &str) -> Result<Self, String> {
        let (ws, _) = connect_async(ws_url)
            .await
            .map_err(|e| format!("gagal konek CDP WebSocket {ws_url}: {e}"))?;
        Ok(Self {
            ws,
            next_id: 1,
            diag: PageDiagnostics::default(),
        })
    }

    /// Kirim perintah CDP (opsional terikat `session_id`) dan tunggu respons ber-`id` sama.
    pub async fn call(
        &mut self,
        session_id: Option<&str>,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let mut req = json!({ "id": id, "method": method, "params": params });
        if let Some(sid) = session_id {
            req["sessionId"] = Value::String(sid.to_string());
        }
        self.ws
            .send(Message::Text(req.to_string().into()))
            .await
            .map_err(|e| format!("gagal kirim CDP {method}: {e}"))?;

        tokio::time::timeout(timeout, async {
            while let Some(frame) = self.ws.next().await {
                let msg = frame.map_err(|e| format!("CDP stream error: {e}"))?;
                let Message::Text(txt) = msg else { continue };
                let Ok(v) = serde_json::from_str::<Value>(&txt) else { continue };
                if v.get("id").and_then(Value::as_u64) == Some(id) {
                    if let Some(err) = v.get("error") {
                        return Err(format!("CDP {method} gagal: {err}"));
                    }
                    return Ok(v.get("result").cloned().unwrap_or(Value::Null));
                }
                self.capture_event(&v);
            }
            Err(format!("koneksi CDP tertutup saat menunggu {method}"))
        })
        .await
        .map_err(|_| format!("timeout menunggu CDP {method}"))?
    }

    /// Serap event tertunda selama `dur` (mis. setelah navigasi/klik untuk menangkap error async).
    pub async fn drain_events(&mut self, dur: Duration) {
        let deadline = tokio::time::Instant::now() + dur;
        loop {
            let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
            if rem.is_zero() {
                break;
            }
            match tokio::time::timeout(rem, self.ws.next()).await {
                Ok(Some(Ok(Message::Text(txt)))) => {
                    if let Ok(v) = serde_json::from_str::<Value>(&txt) {
                        self.capture_event(&v);
                    }
                }
                _ => break,
            }
        }
    }

    fn capture_event(&mut self, v: &Value) {
        let Some(method) = v.get("method").and_then(Value::as_str) else { return };
        let params = v.get("params").unwrap_or(&Value::Null);
        match method {
            "Runtime.consoleAPICalled" => {
                let kind = params.get("type").and_then(Value::as_str).unwrap_or("");
                if matches!(kind, "error" | "assert") {
                    let msg = format_console_args(params.get("args"));
                    self.diag.console_errors.push(format!("[console.{kind}] {msg}"));
                }
            }
            "Runtime.exceptionThrown" => {
                let text = params
                    .pointer("/exceptionDetails/exception/description")
                    .or_else(|| params.pointer("/exceptionDetails/text"))
                    .and_then(Value::as_str)
                    .unwrap_or("Uncaught exception");
                self.diag.page_exceptions.push(text.to_string());
            }
            "Log.entryAdded" => {
                let level = params.pointer("/entry/level").and_then(Value::as_str).unwrap_or("");
                if level == "error" {
                    let text = params.pointer("/entry/text").and_then(Value::as_str).unwrap_or("");
                    if !text.is_empty() {
                        self.diag.console_errors.push(format!("[log] {text}"));
                    }
                }
            }
            "Network.responseReceived" => {
                let status = params.pointer("/response/status").and_then(Value::as_u64).unwrap_or(200);
                if status >= 400 {
                    let url = params.pointer("/response/url").and_then(Value::as_str).unwrap_or("?");
                    self.diag.failed_requests.push(format!("HTTP {status} {url}"));
                }
            }
            "Network.loadingFailed" => {
                let err = params.get("errorText").and_then(Value::as_str).unwrap_or("failed");
                if err != "net::ERR_ABORTED" {
                    self.diag.failed_requests.push(format!("NET {err}"));
                }
            }
            _ => {}
        }
    }
}

fn format_console_args(args: Option<&Value>) -> String {
    let Some(arr) = args.and_then(Value::as_array) else { return String::new() };
    arr.iter()
        .filter_map(|a| {
            a.get("value")
                .and_then(|v| v.as_str().map(str::to_string).or_else(|| Some(v.to_string())))
                .or_else(|| a.get("description").and_then(Value::as_str).map(str::to_string))
        })
        .collect::<Vec<_>>()
        .join(" ")
}
