use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{Mutex, OwnedSemaphorePermit, Semaphore};

struct BrowserProc {
    child: Child,
    ws_url: String,
    profile_dir: PathBuf,
    last_used: Instant,
}

/// Pool browser Chromium *lazy-launch* dengan *auto-close* saat idle & batas tab paralel (`Semaphore`).
#[derive(Clone)]
pub struct BrowserPool {
    chromium_bin: PathBuf,
    idle_ttl: Duration,
    inner: Arc<Mutex<Option<BrowserProc>>>,
    permits: Arc<Semaphore>,
}

impl BrowserPool {
    pub fn new(chromium_bin: PathBuf, idle_secs: u64, max_concurrent_pages: usize) -> Self {
        let pool = Self {
            chromium_bin,
            idle_ttl: Duration::from_secs(idle_secs),
            inner: Arc::new(Mutex::new(None)),
            permits: Arc::new(Semaphore::new(max_concurrent_pages.clamp(1, 8))),
        };
        pool.spawn_idle_reaper();
        pool
    }

    fn spawn_idle_reaper(&self) {
        let inner = Arc::clone(&self.inner);
        let ttl = self.idle_ttl;
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(15));
            loop {
                tick.tick().await;
                let mut guard = inner.lock().await;
                if let Some(proc) = guard.as_mut()
                    && proc.last_used.elapsed() >= ttl
                    && let Some(dead) = guard.take()
                {
                    shutdown_proc(dead).await;
                }
            }
        });
    }

    /// Ambil slot paralel + WebSocket URL browser; otomatis antre bila slot penuh (mencegah lonjakan RAM).
    pub async fn acquire_page_slot(&self) -> Result<(String, OwnedSemaphorePermit), String> {
        let permit = Arc::clone(&self.permits)
            .acquire_owned()
            .await
            .map_err(|_| "browser pool sedang berhenti".to_string())?;
        let ws = self.ws_url().await?;
        Ok((ws, permit))
    }

    pub fn available_slots(&self) -> usize {
        self.permits.available_permits()
    }

    /// Ambil WebSocket URL browser; luncurkan Chromium hanya bila belum berjalan.
    pub async fn ws_url(&self) -> Result<String, String> {
        let mut guard = self.inner.lock().await;
        if let Some(proc) = guard.as_mut() {
            if proc.child.try_wait().ok().flatten().is_none() {
                proc.last_used = Instant::now();
                return Ok(proc.ws_url.clone());
            }
            if let Some(dead) = guard.take() {
                shutdown_proc(dead).await;
            }
        }
        let proc = launch_chromium(&self.chromium_bin).await?;
        let url = proc.ws_url.clone();
        *guard = Some(proc);
        Ok(url)
    }

    /// Status ringkas untuk `gw_status`.
    pub async fn is_running(&self) -> bool {
        let mut guard = self.inner.lock().await;
        match guard.as_mut() {
            Some(proc) => proc.child.try_wait().ok().flatten().is_none(),
            None => false,
        }
    }

    /// Matikan Chromium secara eksplisit (dipanggil saat gateway berhenti / SIGTERM / Ctrl+C).
    pub async fn shutdown(&self) {
        let mut guard = self.inner.lock().await;
        if let Some(proc) = guard.take() {
            shutdown_proc(proc).await;
        }
    }
}

async fn shutdown_proc(mut proc: BrowserProc) {
    let _ = proc.child.kill().await;
    let _ = proc.child.wait().await;
    let _ = std::fs::remove_dir_all(&proc.profile_dir);
}

async fn launch_chromium(bin: &PathBuf) -> Result<BrowserProc, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let profile_dir = std::env::temp_dir().join(format!("noctis-chromium-{stamp}"));
    let _ = std::fs::create_dir_all(&profile_dir);

    let mut cmd = Command::new(bin);
    cmd.args([
        "--headless=new",
        "--disable-gpu",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-background-networking",
        "--disable-extensions",
        "--mute-audio",
        "--remote-debugging-port=0",
    ])
    .arg(format!("--user-data-dir={}", profile_dir.display()))
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::piped())
    .kill_on_drop(true);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("gagal menjalankan Chromium ({}): {e}", bin.display()))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "stderr Chromium tidak tersedia".to_string())?;
    let mut lines = BufReader::new(stderr).lines();

    let ws_url = tokio::time::timeout(Duration::from_secs(12), async {
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(idx) = line.find("ws://") {
                return Ok(line[idx..].trim().to_string());
            }
        }
        Err("Chromium keluar sebelum membuka DevTools WebSocket".to_string())
    })
    .await
    .map_err(|_| "timeout menunggu DevTools WebSocket Chromium".to_string())??;

    tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });

    Ok(BrowserProc {
        child,
        ws_url,
        profile_dir,
        last_used: Instant::now(),
    })
}
