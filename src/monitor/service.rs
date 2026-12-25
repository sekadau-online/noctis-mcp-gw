use crate::helpers::atomic_io::write_atomic;
use crate::mcp::registry::AppContext;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const SERVICE_NAME: &str = "noctis-mcp-gw-monitor";

/// Buka URL di browser default desktop (non-blocking; aman diabaikan di lingkungan SSH/headless).
pub fn open_browser(url: &str) {
    #[cfg(target_os = "linux")]
    let _ = Command::new("xdg-open").arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    #[cfg(target_os = "windows")]
    let _ = Command::new("cmd").args(["/C", "start", "", url]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

/// Jadwalkan restart bersih proses daemon (matikan Chromium lalu re-exec binary baru pada Unix).
pub fn schedule_restart(ctx: AppContext) {
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(350)).await;
        ctx.browser.shutdown().await;
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            if let Ok(exe) = std::env::current_exe() {
                let args: Vec<_> = std::env::args_os().skip(1).collect();
                let _ = Command::new(exe).args(args).exec();
            }
        }
        std::process::exit(0);
    });
}

/// Periksa status pemasangan background service OS (`systemd --user` di Linux / `LaunchAgent` di macOS).
pub fn service_status() -> Value {
    let path = service_file_path();
    let installed = path.as_ref().is_some_and(|p| p.exists());
    json!({
        "supported": cfg!(any(target_os = "linux", target_os = "macos")),
        "platform": std::env::consts::OS,
        "installed": installed,
        "service_path": path.map(|p| p.display().to_string()).unwrap_or_default(),
    })
}

/// Pasang background service user-level agar dashboard otomatis menyala saat PC/server reboot.
pub fn install_service(policy_path: &Path, bind_addr: &str) -> Result<Value, String> {
    let exe = std::env::current_exe().map_err(|e| format!("gagal baca path binary: {e}"))?;
    let unit_path = service_file_path().ok_or_else(|| "instalasi service otomatis saat ini mendukung Linux (systemd --user) & macOS (LaunchAgent)".to_string())?;

    #[cfg(target_os = "linux")]
    {
        let unit = format!(
            "[Unit]\nDescription=Noctis MCP Gateway Monitor Dashboard\nAfter=network.target\n\n[Service]\nType=simple\nExecStart={} --policy {} --dashboard {}\nRestart=on-failure\nRestartSec=3\n\n[Install]\nWantedBy=default.target\n",
            exe.display(),
            policy_path.display(),
            bind_addr
        );
        write_atomic(&unit_path, unit.as_bytes())?;
        let activated = Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .status()
            .is_ok_and(|s| s.success())
            && Command::new("systemctl")
                .args(["--user", "enable", "--now", &format!("{SERVICE_NAME}.service")])
                .status()
                .is_ok_and(|s| s.success());
        Ok(json!({
            "ok": true,
            "service_path": unit_path.display().to_string(),
            "activated": activated,
            "message": if activated {
                "Service systemd --user terpasang & aktif."
            } else {
                "File unit systemd ditulis; jalankan `systemctl --user enable --now noctis-mcp-gw-monitor.service` di sesi desktop/user Anda."
            }
        }))
    }

    #[cfg(target_os = "macos")]
    {
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>\n<key>Label</key><string>id.noctis.mcp-gw.monitor</string>\n<key>ProgramArguments</key><array><string>{}</string><string>--policy</string><string>{}</string><string>--dashboard</string><string>{}</string></array>\n<key>RunAtLoad</key><true/>\n<key>KeepAlive</key><true/>\n</dict></plist>\n",
            exe.display(),
            policy_path.display(),
            bind_addr
        );
        write_atomic(&unit_path, plist.as_bytes())?;
        let activated = Command::new("launchctl")
            .args(["load", "-w", &unit_path.to_string_lossy()])
            .status()
            .is_ok_and(|s| s.success());
        Ok(json!({
            "ok": true,
            "service_path": unit_path.display().to_string(),
            "activated": activated,
            "message": "LaunchAgent macOS berhasil dipasang."
        }))
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (exe, policy_path, bind_addr, unit_path);
        Err("platform ini belum mendukung instalasi service otomatis".into())
    }
}

/// Hapus background service user-level.
pub fn uninstall_service() -> Result<Value, String> {
    let unit_path = service_file_path().ok_or_else(|| "platform tidak didukung".to_string())?;
    #[cfg(target_os = "linux")]
    {
        let _ = Command::new("systemctl")
            .args(["--user", "disable", "--now", &format!("{SERVICE_NAME}.service")])
            .status();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("launchctl")
            .args(["unload", "-w", &unit_path.to_string_lossy()])
            .status();
    }
    let existed = unit_path.exists();
    if existed {
        std::fs::remove_file(&unit_path).map_err(|e| format!("gagal hapus unit service: {e}"))?;
    }
    #[cfg(target_os = "linux")]
    {
        let _ = Command::new("systemctl").args(["--user", "daemon-reload"]).status();
    }
    Ok(json!({
        "ok": true,
        "removed": existed,
        "service_path": unit_path.display().to_string()
    }))
}

fn service_file_path() -> Option<PathBuf> {
    let home = std::env::var("HOME").ok()?;
    #[cfg(target_os = "linux")]
    {
        Some(PathBuf::from(home).join(format!(".config/systemd/user/{SERVICE_NAME}.service")))
    }
    #[cfg(target_os = "macos")]
    {
        Some(PathBuf::from(home).join("Library/LaunchAgents/id.noctis.mcp-gw.monitor.plist"))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = home;
        None
    }
}
