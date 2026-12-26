use crate::policy::Policy;
use url::Url;

/// Validasi URL terhadap allowlist skema (http/https), host, dan port dalam `Policy`.
pub fn validate_url(raw: &str, policy: &Policy) -> Result<Url, String> {
    let parsed = Url::parse(raw.trim()).map_err(|e| format!("URL tidak valid '{raw}': {e}"))?;
    match parsed.scheme() {
        "http" | "https" => {}
        other => return Err(format!("skema URL '{other}' ditolak (hanya http/https)")),
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("kredensial di dalam URL ditolak demi keamanan".into());
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| "URL tidak memiliki host".to_string())?
        .to_ascii_lowercase();
    let host_ok = policy
        .allowed_hosts
        .iter()
        .any(|allowed| allowed == &host || (allowed == "localhost" && host == "[::1]"));
    if !host_ok {
        return Err(format!(
            "host '{host}' tidak masuk allowlist {:?}",
            policy.allowed_hosts
        ));
    }
    if !policy.allow_all_local_ports && !policy.allowed_ports.is_empty() {
        let port = parsed
            .port_or_known_default()
            .ok_or_else(|| "port URL tidak dapat ditentukan".to_string())?;
        if !policy.allowed_ports.contains(&port) {
            return Err(format!(
                "port {port} tidak masuk allowlist {:?}",
                policy.allowed_ports
            ));
        }
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_localhost_and_blocks_external_hosts() {
        let pol = Policy::default();
        assert!(validate_url("http://localhost:5173/chart", &pol).is_ok());
        assert!(validate_url("http://127.0.0.1:8080", &pol).is_ok());
        assert!(validate_url("http://localhost:9999", &pol).is_err());
        assert!(validate_url("https://example.com", &pol).is_err());
        assert!(validate_url("file:///etc/passwd", &pol).is_err());
        assert!(validate_url("http://user:pass@localhost:5173", &pol).is_err());
    }

    #[test]
    fn enforces_allowed_ports_and_respects_opt_in_all_ports() {
        let pol = Policy { allowed_ports: vec![5173, 3000], ..Policy::default() };
        assert!(validate_url("http://localhost:5173", &pol).is_ok());
        assert!(validate_url("http://localhost:9999", &pol).is_err());
        let open = Policy { allow_all_local_ports: true, ..pol };
        assert!(validate_url("http://localhost:9999", &open).is_ok());
    }
}
