use std::net::SocketAddr;
use std::path::Path;

/// Validasi alamat bind sebagai `SocketAddr` ketat (anti injeksi directive systemd/plist).
pub fn validate_bind_addr(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("bind_addr wajib diisi (contoh: 127.0.0.1:8788)".into());
    }
    let addr: SocketAddr = trimmed.parse().map_err(|_| {
        format!(
            "bind_addr '{trimmed}' tidak valid; gunakan format IP:PORT (contoh: 127.0.0.1:8788 atau [::1]:8788)"
        )
    })?;
    if addr.port() == 0 {
        return Err("port pada bind_addr tidak boleh 0 untuk background service".into());
    }
    Ok(addr.to_string())
}

/// Pastikan path aman ditulis ke file unit OS (tolak karakter kontrol seperti newline/NUL).
pub fn sanitize_service_path(path: &Path, label: &str) -> Result<String, String> {
    let text = path
        .to_str()
        .ok_or_else(|| format!("path {label} bukan UTF-8 valid"))?;
    if text.chars().any(|c| c.is_control()) {
        return Err(format!(
            "path {label} mengandung karakter kontrol yang ditolak"
        ));
    }
    Ok(text.to_string())
}

/// Escape argumen sesuai aturan quoting systemd `ExecStart=`.
pub fn systemd_quote(arg: &str) -> String {
    let escaped = arg.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

/// Escape karakter khusus XML untuk `LaunchAgent` plist macOS.
pub fn xml_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Render isi file unit `systemd --user` secara aman.
pub fn render_systemd_unit(exe: &str, policy: &str, bind_addr: &str) -> String {
    format!(
        "[Unit]\n\
         Description=Noctis MCP Gateway Monitor Dashboard\n\
         After=network.target\n\n\
         [Service]\n\
         Type=simple\n\
         ExecStart={} --policy {} --dashboard {}\n\
         Restart=on-failure\n\
         RestartSec=3\n\n\
         [Install]\n\
         WantedBy=default.target\n",
        systemd_quote(exe),
        systemd_quote(policy),
        bind_addr
    )
}

/// Render isi file `LaunchAgent` plist macOS secara aman.
pub fn render_launchd_plist(exe: &str, policy: &str, bind_addr: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\"><dict>\n\
         <key>Label</key><string>id.noctis.mcp-gw.monitor</string>\n\
         <key>ProgramArguments</key><array>\
         <string>{}</string>\
         <string>--policy</string>\
         <string>{}</string>\
         <string>--dashboard</string>\
         <string>{}</string>\
         </array>\n\
         <key>RunAtLoad</key><true/>\n\
         <key>KeepAlive</key><true/>\n\
         </dict></plist>\n",
        xml_escape(exe),
        xml_escape(policy),
        xml_escape(bind_addr)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_injected_bind_addr_and_quotes_paths() {
        assert_eq!(
            validate_bind_addr("127.0.0.1:8788").unwrap(),
            "127.0.0.1:8788"
        );
        assert_eq!(validate_bind_addr("[::1]:8788").unwrap(), "[::1]:8788");
        assert!(validate_bind_addr("127.0.0.1:8788\nExecStartPost=/bin/sh").is_err());
        assert!(validate_bind_addr("127.0.0.1:0").is_err());
        assert!(validate_bind_addr("localhost:8788").is_err());

        let unit = render_systemd_unit(
            "/opt/my dir/noctis",
            "/etc/noctis/policy.json",
            "127.0.0.1:8788",
        );
        assert!(unit.contains(
            "ExecStart=\"/opt/my dir/noctis\" --policy \"/etc/noctis/policy.json\" --dashboard 127.0.0.1:8788"
        ));
        let plist = render_launchd_plist("/opt/a&b", "/etc/p<1>.json", "127.0.0.1:8788");
        assert!(plist.contains("/opt/a&amp;b"));
        assert!(plist.contains("/etc/p&lt;1&gt;.json"));
    }
}
