use crate::helpers::auth::sha256_hex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static FALLBACK_SEQ: AtomicU64 = AtomicU64::new(1);

/// Isi buffer dengan byte acak kriptografis dari OS CSPRNG (`getrandom`) lintas platform.
pub fn fill_random_bytes(buf: &mut [u8]) -> Result<(), String> {
    getrandom::fill(buf).map_err(|e| format!("gagal membaca OS CSPRNG: {e}"))
}

/// Hasilkan string heksadesimal acak kriptografis sepanjang `num_bytes * 2` karakter.
pub fn random_hex(num_bytes: usize) -> Result<String, String> {
    let mut buf = vec![0u8; num_bytes];
    fill_random_bytes(&mut buf)?;
    Ok(bytes_to_hex(&buf))
}

/// Hasilkan hex acak kriptografis dari OS CSPRNG; hanya fallback ke SHA-256 jika OS RNG gagal.
pub fn random_hex_with_domain(num_bytes: usize, domain: &str) -> String {
    if let Ok(hex) = random_hex(num_bytes) {
        return hex;
    }
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = FALLBACK_SEQ.fetch_add(1, Ordering::Relaxed);
    let digest = sha256_hex(&format!(
        "{domain}:{ts}:{seq}:{}",
        std::process::id()
    ));
    let target_len = (num_bytes * 2).min(digest.len());
    digest[..target_len].to_string()
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_unique_csprng_hex_tokens() {
        let a = random_hex(32).unwrap();
        let b = random_hex(32).unwrap();
        assert_eq!(a.len(), 64);
        assert_eq!(b.len(), 64);
        assert_ne!(a, b);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
    }
}
