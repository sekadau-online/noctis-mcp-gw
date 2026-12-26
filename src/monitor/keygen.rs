use crate::helpers::entropy::fill_random_bytes;
use base64::Engine;
use ed25519_dalek::SigningKey;

/// Prefix DER PKCS#8 v1 standar RFC 8410 untuk kunci privat Ed25519 32-byte (kompatibel OpenSSL `pkeyutl`).
const ED25519_PKCS8_PREFIX: [u8; 16] = [
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06,
    0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
];

pub struct GeneratedSigningKey {
    pub private_pem: String,
    pub public_hex: String,
}

/// Buat pasangan kunci Ed25519 menggunakan OS CSPRNG (`getrandom`) lintas platform.
pub fn generate_ed25519_keypair() -> Result<GeneratedSigningKey, String> {
    let mut seed = [0u8; 32];
    fill_random_bytes(&mut seed)?;
    Ok(format_keypair(&seed))
}

pub fn format_keypair(seed: &[u8; 32]) -> GeneratedSigningKey {
    let sk = SigningKey::from_bytes(seed);
    let pk = sk.verifying_key().to_bytes();
    let public_hex: String = pk.iter().map(|b| format!("{b:02x}")).collect();

    let mut der = Vec::with_capacity(48);
    der.extend_from_slice(&ED25519_PKCS8_PREFIX);
    der.extend_from_slice(seed);
    let b64 = base64::engine::general_purpose::STANDARD.encode(der);
    let private_pem = format!(
        "-----BEGIN PRIVATE KEY-----\n{b64}\n-----END PRIVATE KEY-----\n"
    );

    GeneratedSigningKey {
        private_pem,
        public_hex,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitor::updater_verify::verify_ed25519_signature;
    use ed25519_dalek::Signer;

    #[test]
    fn generates_valid_pkcs8_pem_and_verifiable_public_hex() {
        let kp = generate_ed25519_keypair().unwrap();
        assert!(kp.private_pem.starts_with("-----BEGIN PRIVATE KEY-----"));
        assert_eq!(kp.public_hex.len(), 64);

        let seed = [42u8; 32];
        let det = format_keypair(&seed);
        let sig = SigningKey::from_bytes(&seed)
            .sign(b"SHA256SUMS")
            .to_bytes();
        assert!(verify_ed25519_signature(&det.public_hex, b"SHA256SUMS", &sig).is_ok());
    }
}
