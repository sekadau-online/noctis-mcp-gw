use crate::mcp::http_codec::{MAX_BODY_BYTES, READ_TIMEOUT};
use tokio::io::AsyncReadExt;
use tokio::net::TcpStream;

/// Baca body `Transfer-Encoding: chunked` dari stream HTTP hingga terminator `0\r\n\r\n`.
pub async fn read_chunked_body(
    stream: &mut TcpStream,
    buf: &mut Vec<u8>,
) -> Result<Vec<u8>, (u16, String)> {
    let mut chunk = [0u8; 4096];
    tokio::time::timeout(READ_TIMEOUT, async {
        loop {
            if let Some(decoded) = try_decode_chunked(buf)? {
                return Ok(decoded);
            }
            if buf.len() > MAX_BODY_BYTES + 64 * 1024 {
                return Err((413, r#"{"error":"chunked body melebihi batas"}"#.into()));
            }
            let n = stream
                .read(&mut chunk)
                .await
                .map_err(|e| (400, format!(r#"{{"error":"baca chunk gagal: {e}"}}"#)))?;
            if n == 0 {
                return Err((
                    400,
                    r#"{"error":"chunked body terpotong sebelum terminator"}"#.into(),
                ));
            }
            buf.extend_from_slice(&chunk[..n]);
        }
    })
    .await
    .map_err(|_| (408, r#"{"error":"timeout baca chunked body"}"#.into()))?
}

/// Decode HTTP/1.1 `Transfer-Encoding: chunked`; kembalikan `Ok(None)` bila data belum lengkap.
pub fn try_decode_chunked(buf: &[u8]) -> Result<Option<Vec<u8>>, (u16, String)> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    loop {
        let Some(rel_crlf) = buf[pos..].windows(2).position(|w| w == b"\r\n") else {
            return Ok(None);
        };
        let size_line = std::str::from_utf8(&buf[pos..pos + rel_crlf])
            .map_err(|_| (400, r#"{"error":"ukuran chunk bukan UTF-8"}"#.into()))?;
        let hex = size_line.split(';').next().unwrap_or("").trim();
        if hex.is_empty() || hex.len() > 16 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err((400, r#"{"error":"ukuran chunk tidak valid"}"#.into()));
        }
        let size = usize::from_str_radix(hex, 16)
            .map_err(|_| (400, r#"{"error":"ukuran chunk tidak valid"}"#.into()))?;
        pos += rel_crlf + 2;
        if size == 0 {
            let rem = &buf[pos..];
            if rem.len() < 2 {
                return Ok(None);
            }
            if rem.starts_with(b"\r\n") {
                return Ok(Some(out));
            }
            // Dukung trailer headers RFC 9112 yang diakhiri \r\n\r\n dengan batas ukuran ketat
            if rem.len() > 4096 {
                return Err((400, r#"{"error":"trailer chunked terlalu besar"}"#.into()));
            }
            if let Some(end) = rem.windows(4).position(|w| w == b"\r\n\r\n") {
                let trailer = &rem[..end];
                if trailer.split(|&b| b == b'\n').all(|l| l.contains(&b':')) {
                    return Ok(Some(out));
                }
                return Err((400, r#"{"error":"terminator chunked tidak valid"}"#.into()));
            }
            if !rem.contains(&b':') && rem.len() >= 2 && rem.contains(&b'\n') {
                return Err((400, r#"{"error":"terminator chunked tidak valid"}"#.into()));
            }
            return Ok(None);
        }
        if out.len().saturating_add(size) > MAX_BODY_BYTES {
            return Err((413, r#"{"error":"body melebihi 2 MB"}"#.into()));
        }
        if buf.len() < pos + size + 2 {
            return Ok(None);
        }
        out.extend_from_slice(&buf[pos..pos + size]);
        if &buf[pos + size..pos + size + 2] != b"\r\n" {
            return Err((
                400,
                r#"{"error":"delimiter CRLF chunk tidak valid"}"#.into(),
            ));
        }
        pos += size + 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_chunked_payload_accurately() {
        let wire = b"5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
        assert_eq!(
            try_decode_chunked(wire).unwrap(),
            Some(b"hello world".to_vec())
        );
        assert_eq!(try_decode_chunked(b"5\r\nhel").unwrap(), None);
    }
}
