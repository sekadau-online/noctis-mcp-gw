/// Isi buffer dengan byte acak kriptografis dari OS CSPRNG (`getrandom`) lintas platform (fail-closed).
pub fn fill_random_bytes(buf: &mut [u8]) -> Result<(), String> {
    getrandom::fill(buf).map_err(|e| format!("gagal membaca OS CSPRNG: {e}"))
}

/// Hasilkan string heksadesimal acak kriptografis sepanjang `num_bytes * 2` karakter (tanpa fallback lemah).
pub fn random_hex(num_bytes: usize) -> Result<String, String> {
    let mut buf = vec![0u8; num_bytes];
    fill_random_bytes(&mut buf)?;
    Ok(bytes_to_hex(&buf))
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
