use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use url::Url;

/// Deteksi alamat IP privat, loopback, link-local (termasuk metadata cloud 169.254.169.254), atau khusus.
pub fn is_private_or_special_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_private_v4(v4),
        IpAddr::V6(v6) => is_private_v6(v6),
    }
}

fn is_private_v4(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    v4.is_private()
        || v4.is_loopback()
        || v4.is_link_local()
        || v4.is_broadcast()
        || v4.is_documentation()
        || v4.is_unspecified()
        || v4.is_multicast()
        || (o[0] == 100 && (64..=127).contains(&o[1]))
        || (o[0] == 198 && matches!(o[1], 18 | 19))
        || o[0] >= 240
}

fn is_private_v6(v6: Ipv6Addr) -> bool {
    if let Some(mapped) = v6.to_ipv4_mapped() {
        return is_private_v4(mapped);
    }
    let seg0 = v6.segments()[0];
    v6.is_loopback()
        || v6.is_unspecified()
        || v6.is_multicast()
        || (seg0 & 0xfe00) == 0xfc00
        || (seg0 & 0xffc0) == 0xfe80
}

/// Validasi URL webhook alert default (strict: wajib HTTPS publik, tolak loopback/IP privat/kredensial).
pub fn is_allowed_webhook_url(raw: &str) -> bool {
    is_allowed_webhook_url_with_opts(raw, false)
}

/// Validasi URL webhook alert dengan opt-in `allow_local` (khusus pengujian lokal `127.0.0.1`/`localhost`).
pub fn is_allowed_webhook_url_with_opts(raw: &str, allow_local: bool) -> bool {
    let Ok(u) = Url::parse(raw.trim()) else {
        return false;
    };
    if !u.username().is_empty() || u.password().is_some() {
        return false;
    }
    let Some(host) = u.host_str().map(|h| h.to_ascii_lowercase()) else {
        return false;
    };
    if host.is_empty() {
        return false;
    }
    if allow_local
        && u.scheme() == "http"
        && matches!(host.as_str(), "127.0.0.1" | "localhost" | "[::1]")
    {
        return true;
    }
    if u.scheme() != "https" {
        return false;
    }
    if matches!(host.as_str(), "localhost" | "localhost.localdomain") || host.ends_with(".local") {
        return false;
    }
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<IpAddr>() {
        return !is_private_or_special_ip(ip);
    }
    true
}

/// Verifikasi resolusi DNS tujuan webhook sebelum koneksi HTTP untuk mencegah SSRF / DNS rebinding.
pub async fn verify_webhook_dns(raw_url: &str, allow_local: bool) -> Result<(), String> {
    if allow_local {
        return Ok(());
    }
    let parsed = Url::parse(raw_url).map_err(|e| format!("URL webhook tidak valid: {e}"))?;
    let host = parsed
        .host_str()
        .ok_or_else(|| "URL webhook tidak memiliki host".to_string())?;
    let port = parsed.port_or_known_default().unwrap_or(443);
    let addrs = tokio::net::lookup_host((host, port))
        .await
        .map_err(|e| format!("gagal resolusi DNS webhook '{host}': {e}"))?;
    let mut count = 0usize;
    for sock in addrs {
        count += 1;
        if is_private_or_special_ip(sock.ip()) {
            return Err(format!(
                "webhook ditolak (anti-SSRF): host '{host}' mengarah ke IP privat/loopback ({})",
                sock.ip()
            ));
        }
    }
    if count == 0 {
        return Err(format!("host webhook '{host}' tidak memiliki record DNS"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_webhook_urls_and_blocks_ssrf_targets() {
        assert!(is_allowed_webhook_url(
            "https://discord.com/api/webhooks/123/abc"
        ));
        assert!(!is_allowed_webhook_url("http://127.0.0.1:9999/hook"));
        assert!(is_allowed_webhook_url_with_opts(
            "http://127.0.0.1:9999/hook",
            true
        ));
        assert!(!is_allowed_webhook_url(
            "https://169.254.169.254/latest/meta-data/"
        ));
        assert!(!is_allowed_webhook_url("https://10.0.0.1/hook"));
        assert!(!is_allowed_webhook_url("https://192.168.1.10/hook"));
        assert!(!is_allowed_webhook_url("https://localhost/hook"));
        assert!(!is_allowed_webhook_url("https://[::1]/hook"));
        assert!(!is_allowed_webhook_url("http://evil.example/hook"));
        assert!(!is_allowed_webhook_url("file:///etc/passwd"));
    }
}
