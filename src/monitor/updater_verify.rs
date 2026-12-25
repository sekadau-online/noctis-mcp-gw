use ed25519_dalek::{Signature, VerifyingKey};
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use std::io::Cursor;
use std::path::{Component, Path};
use tar::Archive;
use url::Url;

/// Validasi host HTTPS unduhan rilis (anti-SSRF: dikunci ketat ke domain GitHub Releases).
pub fn is_allowed_release_url(raw: &str) -> bool {
    let Ok(u) = Url::parse(raw) else { return false };
    if u.scheme() != "https" {
        return false;
    }
    let Some(host) = u.host_str().map(|h| h.to_ascii_lowercase()) else {
        return false;
    };
    matches!(
        host.as_str(),
        "api.github.com"
            | "github.com"
            | "objects.githubusercontent.com"
            | "release-assets.githubusercontent.com"
    )
}

/// Validasi format repo GitHub (`owner/repo`).
pub fn is_valid_repo_slug(repo: &str) -> bool {
    let Some((owner, name)) = repo.trim().split_once('/') else { return false };
    let ok = |s: &str| {
        !s.is_empty()
            && s.len() <= 64
            && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    ok(owner) && ok(name) && !name.contains('/')
}

pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let clean = raw.trim().strip_prefix('v').unwrap_or(raw.trim());
    let mut parts = clean.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.split('-').next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

pub fn is_newer_semver(current: &str, latest: &str) -> bool {
    match (parse_semver(current), parse_semver(latest)) {
        (Some(c), Some(l)) => l > c,
        _ => false,
    }
}

/// Verifikasi signature mentah 64-byte Ed25519 (kompatibel `openssl pkeyutl -sign -rawin`).
pub fn verify_ed25519_signature(
    public_key_hex: &str,
    message: &[u8],
    sig_bytes: &[u8],
) -> Result<(), String> {
    let pk_bytes = decode_hex_32(public_key_hex)?;
    let vk = VerifyingKey::from_bytes(&pk_bytes)
        .map_err(|e| format!("public key Ed25519 tidak valid: {e}"))?;
    let sig_arr: [u8; 64] = sig_bytes
        .try_into()
        .map_err(|_| format!("panjang SHA256SUMS.sig harus 64 byte, aktual {}B", sig_bytes.len()))?;
    let sig = Signature::from_bytes(&sig_arr);
    vk.verify_strict(message, &sig)
        .map_err(|_| "verifikasi signature Ed25519 SHA256SUMS.sig GAGAL".into())
}

/// Cari hash SHA-256 hex untuk nama berkas aset di dalam berkas `SHA256SUMS`.
pub fn parse_sha256sums(sums_text: &str, asset_name: &str) -> Result<String, String> {
    for line in sums_text.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else { continue };
        let Some(file) = parts.next() else { continue };
        let clean_file = file.trim_start_matches('*');
        if clean_file == asset_name && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(hash.to_ascii_lowercase());
        }
    }
    Err(format!("entri '{asset_name}' tidak ditemukan di SHA256SUMS"))
}

pub fn verify_sha256_bytes(data: &[u8], expected_hex: &str) -> Result<(), String> {
    let digest = Sha256::digest(data);
    let mut actual = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut actual, "{b:02x}");
    }
    if actual != expected_hex.trim().to_ascii_lowercase() {
        return Err(format!("checksum SHA-256 tidak cocok (expected {expected_hex}, actual {actual})"));
    }
    Ok(())
}

/// Ekstrak hanya binary target dari arsip `.tar.gz` atau `.zip` (tolak path traversal & symlink).
pub fn extract_binary_safe(
    archive_bytes: &[u8],
    is_zip: bool,
    bin_name: &str,
    dest: &Path,
) -> Result<(), String> {
    if is_zip {
        let mut zip = zip::ZipArchive::new(Cursor::new(archive_bytes))
            .map_err(|e| format!("arsip zip rusak: {e}"))?;
        for i in 0..zip.len() {
            let mut file = zip.by_index(i).map_err(|e| format!("baca entri zip gagal: {e}"))?;
            if file.is_dir() || file.is_symlink() { continue; }
            let Some(p) = file.enclosed_name() else { continue };
            if p.file_name().and_then(|n| n.to_str()) == Some(bin_name) {
                let mut out = std::fs::File::create(dest).map_err(|e| e.to_string())?;
                std::io::copy(&mut file, &mut out).map_err(|e| e.to_string())?;
                return Ok(());
            }
        }
        return Err(format!("binary '{bin_name}' tidak ditemukan di dalam arsip zip"));
    }

    let gz = GzDecoder::new(Cursor::new(archive_bytes));
    let mut tar = Archive::new(gz);
    let entries = tar.entries().map_err(|e| format!("arsip tar.gz rusak: {e}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|e| format!("baca entri tar gagal: {e}"))?;
        if !entry.header().entry_type().is_file() { continue; }
        let path = entry.path().map_err(|e| e.to_string())?;
        if path.components().any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_))) {
            continue;
        }
        if path.file_name().and_then(|n| n.to_str()) == Some(bin_name) {
            let mut out = std::fs::File::create(dest).map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
            return Ok(());
        }
    }
    Err(format!("binary '{bin_name}' tidak ditemukan di dalam arsip tar.gz"))
}

fn decode_hex_32(hex: &str) -> Result<[u8; 32], String> {
    let clean = hex.trim();
    if clean.len() != 64 {
        return Err("update_public_key_hex harus tepat 64 karakter hex (32 byte Ed25519)".into());
    }
    let mut out = [0u8; 32];
    for i in 0..32 {
        out[i] = u8::from_str_radix(&clean[i * 2..i * 2 + 2], 16)
            .map_err(|_| "update_public_key_hex bukan hex valid".to_string())?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    #[test]
    fn verifies_ed25519_sha256_semver_and_url_guard() {
        assert!(is_newer_semver("0.3.1", "v0.3.2"));
        assert!(!is_newer_semver("0.3.2", "v0.3.1"));
        assert!(is_allowed_release_url("https://github.com/sekadau-online/noctis-mcp-gw/releases"));
        assert!(!is_allowed_release_url("http://github.com/sekadau-online/noctis-mcp-gw"));
        assert!(!is_allowed_release_url("https://evil.example/noctis.tar.gz"));

        let sk = SigningKey::from_bytes(&[7u8; 32]);
        let pk_hex: String = sk.verifying_key().to_bytes().iter().map(|b| format!("{b:02x}")).collect();
        let body = b"deadbeef";
        let sum = {
            let d = Sha256::digest(body);
            d.iter().map(|b| format!("{b:02x}")).collect::<String>()
        };
        let sums = format!("{sum}  noctis-mcp-gw-v0.4.0-x86_64-unknown-linux-gnu.tar.gz\n");
        let sig = sk.sign(sums.as_bytes()).to_bytes();

        assert!(verify_ed25519_signature(&pk_hex, sums.as_bytes(), &sig).is_ok());
        assert!(verify_ed25519_signature(&pk_hex, b"tampered", &sig).is_err());
        let expected = parse_sha256sums(&sums, "noctis-mcp-gw-v0.4.0-x86_64-unknown-linux-gnu.tar.gz").unwrap();
        assert!(verify_sha256_bytes(body, &expected).is_ok());
        assert!(verify_sha256_bytes(b"corrupt", &expected).is_err());
    }
}
