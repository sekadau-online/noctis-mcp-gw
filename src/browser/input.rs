use crate::browser::actions::PageSession;
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;

/// Aksi ringan yang dapat dijalankan pada halaman dalam 1 panggilan makro QA.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PageAction {
    WaitMs { ms: u64 },
    WaitSelector {
        selector: String,
        #[serde(default = "default_wait_ms")]
        timeout_ms: u64,
    },
    Click { selector: String },
    Hover { selector: String },
    Type { selector: String, text: String },
    PressKey { key: String },
    Scroll {
        #[serde(default)]
        x: i32,
        #[serde(default)]
        y: i32,
    },
}

impl PageAction {
    /// Aksi yang memutasi state aplikasi (`click`, `type`, `press_key`) membutuhkan peran `write`.
    pub fn is_mutating(&self) -> bool {
        matches!(self, Self::Click { .. } | Self::Type { .. } | Self::PressKey { .. })
    }
}

fn default_wait_ms() -> u64 {
    5_000
}

/// Eksekusi daftar `PageAction` pada `PageSession` aktif.
pub async fn run_page_actions(page: &mut PageSession, actions: &[PageAction]) -> Result<(), String> {
    for act in actions {
        match act {
            PageAction::WaitMs { ms } => {
                page.drain(Duration::from_millis((*ms).min(10_000))).await;
            }
            PageAction::WaitSelector { selector, timeout_ms } => {
                wait_selector(page, selector, (*timeout_ms).min(15_000)).await?;
            }
            PageAction::Click { selector } => {
                let sel = serde_json::to_string(selector).map_err(|e| e.to_string())?;
                let ok = page
                    .eval_value(&format!(
                        "(() => {{ const el = document.querySelector({sel}); if (!el) return false; el.scrollIntoView({{block:'center'}}); el.click(); return true; }})()"
                    ))
                    .await?;
                if ok != Value::Bool(true) {
                    return Err(format!("elemen click '{selector}' tidak ditemukan"));
                }
                page.drain(Duration::from_millis(120)).await;
            }
            PageAction::Hover { selector } => {
                let sel = serde_json::to_string(selector).map_err(|e| e.to_string())?;
                let ok = page
                    .eval_value(&format!(
                        "(() => {{ const el = document.querySelector({sel}); if (!el) return false; const r = el.getBoundingClientRect(); el.dispatchEvent(new PointerEvent('pointermove', {{bubbles:true, clientX:r.left+r.width/2, clientY:r.top+r.height/2}})); el.dispatchEvent(new MouseEvent('mousemove', {{bubbles:true, clientX:r.left+r.width/2, clientY:r.top+r.height/2}})); return true; }})()"
                    ))
                    .await?;
                if ok != Value::Bool(true) {
                    return Err(format!("elemen hover '{selector}' tidak ditemukan"));
                }
                page.drain(Duration::from_millis(120)).await;
            }
            PageAction::Type { selector, text } => {
                let sel = serde_json::to_string(selector).map_err(|e| e.to_string())?;
                let txt = serde_json::to_string(text).map_err(|e| e.to_string())?;
                let ok = page
                    .eval_value(&format!(
                        "(() => {{ const el = document.querySelector({sel}); if (!el) return false; el.focus(); el.value = {txt}; el.dispatchEvent(new Event('input', {{bubbles:true}})); el.dispatchEvent(new Event('change', {{bubbles:true}})); return true; }})()"
                    ))
                    .await?;
                if ok != Value::Bool(true) {
                    return Err(format!("elemen type '{selector}' tidak ditemukan"));
                }
            }
            PageAction::PressKey { key } => {
                dispatch_key(page, key).await?;
                page.drain(Duration::from_millis(100)).await;
            }
            PageAction::Scroll { x, y } => {
                let _ = page.eval_value(&format!("window.scrollBy({x}, {y}); true")).await?;
            }
        }
    }
    Ok(())
}

async fn wait_selector(page: &mut PageSession, selector: &str, timeout_ms: u64) -> Result<(), String> {
    let sel = serde_json::to_string(selector).map_err(|e| e.to_string())?;
    let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Value::Bool(true)) =
            page.eval_value(&format!("Boolean(document.querySelector({sel}))")).await
        {
            return Ok(());
        }
        page.drain(Duration::from_millis(100)).await;
    }
    Err(format!("timeout menunggu selector '{selector}'"))
}

async fn dispatch_key(page: &mut PageSession, key: &str) -> Result<(), String> {
    let k = key.trim();
    if k.is_empty() {
        return Err("key untuk press_key tidak boleh kosong".into());
    }
    let code = match k {
        "Enter" => "Enter",
        "Escape" => "Escape",
        "Tab" => "Tab",
        "Backspace" => "Backspace",
        "Space" | " " => "Space",
        other => other,
    };
    let text = if k == "Enter" { "\r" } else if k.len() == 1 { k } else { "" };
    page.raw_call(
        "Input.dispatchKeyEvent",
        json!({ "type": "keyDown", "key": k, "code": code, "text": text }),
    )
    .await?;
    page.raw_call(
        "Input.dispatchKeyEvent",
        json!({ "type": "keyUp", "key": k, "code": code }),
    )
    .await?;
    Ok(())
}
