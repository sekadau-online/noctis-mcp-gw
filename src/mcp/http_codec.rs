use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub const MAX_HEADER_BYTES: usize = 16 * 1024;
pub const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
pub const READ_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug)]
pub struct ParsedHttpRequest {
    pub method: String,
    pub path: String,
    pub auth_header: Option<String>,
    pub cookie_header: Option<String>,
    pub origin_header: Option<String>,
    pub forwarded_proto: Option<String>,
    pub session_id: Option<String>,
    pub body: Vec<u8>,
}

/// Baca 1 HTTP/1.1 request dengan batas timeout, batas ukuran, dan dukungan `Transfer-Encoding: chunked`.
pub async fn read_http_request(stream: &mut TcpStream) -> Result<Option<ParsedHttpRequest>, String> {
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    let header_end = tokio::time::timeout(READ_TIMEOUT, async {
        loop {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                return Ok::<Option<usize>, String>(Some(pos + 4));
            }
            if buf.len() >= MAX_HEADER_BYTES {
                let _ = send_json(stream, 431, "Header Too Large", r#"{"error":"header terlalu besar"}"#).await;
                return Ok(None);
            }
            let n = stream.read(&mut chunk).await.map_err(|e| e.to_string())?;
            if n == 0 {
                return Ok(None);
            }
            buf.extend_from_slice(&chunk[..n]);
        }
    })
    .await
    .map_err(|_| "timeout baca header HTTP".to_string())??;

    let Some(header_end) = header_end else { return Ok(None) };

    let mut headers = [httparse::EMPTY_HEADER; 48];
    let mut parsed = httparse::Request::new(&mut headers);
    match parsed.parse(&buf[..header_end]) {
        Ok(httparse::Status::Complete(_)) => {}
        _ => {
            let _ = send_json(stream, 400, "Bad Request", r#"{"error":"HTTP request tidak valid"}"#).await;
            return Ok(None);
        }
    }

    let method = parsed.method.unwrap_or("").to_string();
    let path = parsed.path.unwrap_or("/").to_string();
    let mut content_len: usize = 0;
    let mut is_chunked = false;
    let mut auth_header: Option<String> = None;
    let mut cookie_header: Option<String> = None;
    let mut origin_header: Option<String> = None;
    let mut forwarded_proto: Option<String> = None;
    let mut session_id: Option<String> = None;

    for h in parsed.headers.iter() {
        let Ok(val) = std::str::from_utf8(h.value) else { continue };
        let val = val.trim();
        if h.name.eq_ignore_ascii_case("content-length") {
            content_len = val.parse().unwrap_or(0);
        } else if h.name.eq_ignore_ascii_case("transfer-encoding") {
            is_chunked = val.to_ascii_lowercase().contains("chunked");
        } else if h.name.eq_ignore_ascii_case("authorization") {
            auth_header = Some(val.to_string());
        } else if h.name.eq_ignore_ascii_case("cookie") {
            cookie_header = Some(val.to_string());
        } else if h.name.eq_ignore_ascii_case("origin") {
            origin_header = Some(val.to_string());
        } else if h.name.eq_ignore_ascii_case("x-forwarded-proto") {
            forwarded_proto = Some(val.to_string());
        } else if h.name.eq_ignore_ascii_case("mcp-session-id") {
            session_id = Some(val.to_string());
        }
    }

    let mut raw_body = buf[header_end..].to_vec();
    let body = if is_chunked {
        match read_chunked_body(stream, &mut raw_body).await {
            Ok(b) => b,
            Err(code_msg) => {
                let _ = send_json(stream, code_msg.0, "Bad Request", &code_msg.1).await;
                return Ok(None);
            }
        }
    } else {
        if content_len > MAX_BODY_BYTES {
            let _ = send_json(stream, 413, "Payload Too Large", r#"{"error":"body melebihi 2 MB"}"#).await;
            return Ok(None);
        }
        tokio::time::timeout(READ_TIMEOUT, async {
            while raw_body.len() < content_len {
                let n = stream.read(&mut chunk).await.map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                raw_body.extend_from_slice(&chunk[..n]);
            }
            Ok::<(), String>(())
        })
        .await
        .map_err(|_| "timeout baca body HTTP".to_string())??;
        raw_body.truncate(content_len);
        raw_body
    };

    Ok(Some(ParsedHttpRequest {
        method,
        path,
        auth_header,
        cookie_header,
        origin_header,
        forwarded_proto,
        session_id,
        body,
    }))
}

async fn read_chunked_body(stream: &mut TcpStream, buf: &mut Vec<u8>) -> Result<Vec<u8>, (u16, String)> {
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
                return Err((400, r#"{"error":"chunked body terpotong sebelum terminator"}"#.into()));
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
        let size = usize::from_str_radix(hex, 16)
            .map_err(|_| (400, r#"{"error":"ukuran chunk tidak valid"}"#.into()))?;
        pos += rel_crlf + 2;
        if size == 0 {
            if buf.len() < pos + 2 {
                return Ok(None);
            }
            return Ok(Some(out));
        }
        if out.len().saturating_add(size) > MAX_BODY_BYTES {
            return Err((413, r#"{"error":"body melebihi 2 MB"}"#.into()));
        }
        if buf.len() < pos + size + 2 {
            return Ok(None);
        }
        out.extend_from_slice(&buf[pos..pos + size]);
        if &buf[pos + size..pos + size + 2] != b"\r\n" {
            return Err((400, r#"{"error":"delimiter CRLF chunk tidak valid"}"#.into()));
        }
        pos += size + 2;
    }
}

pub async fn send_bytes_with_headers(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
    content_type: &str,
    extra_headers: &[(&str, &str)],
    body: &[u8],
) -> Result<(), String> {
    let mut head = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: {content_type}\r\n"
    );
    for (k, v) in extra_headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str(&format!("Content-Length: {}\r\nConnection: close\r\n\r\n", body.len()));
    stream.write_all(head.as_bytes()).await.map_err(|e| e.to_string())?;
    stream.write_all(body).await.map_err(|e| e.to_string())?;
    stream.flush().await.map_err(|e| e.to_string())
}

pub async fn send_json_with_headers(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
    extra_headers: &[(&str, &str)],
    body: &str,
) -> Result<(), String> {
    send_bytes_with_headers(stream, code, reason, "application/json", extra_headers, body.as_bytes()).await
}

pub async fn send_json(stream: &mut TcpStream, code: u16, reason: &str, body: &str) -> Result<(), String> {
    send_json_with_headers(stream, code, reason, &[], body).await
}

pub async fn send_empty(stream: &mut TcpStream, code: u16, reason: &str) -> Result<(), String> {
    let resp = format!("HTTP/1.1 {code} {reason}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    stream.write_all(resp.as_bytes()).await.map_err(|e| e.to_string())?;
    stream.flush().await.map_err(|e| e.to_string())
}

pub async fn send_rate_limited(stream: &mut TcpStream, retry_after_secs: u64) -> Result<(), String> {
    let body = format!(r#"{{"error":"rate limit terlampaui","retry_after_secs":{retry_after_secs}}}"#);
    let resp = format!(
        "HTTP/1.1 429 Too Many Requests\r\nContent-Type: application/json\r\nRetry-After: {retry_after_secs}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(resp.as_bytes()).await.map_err(|e| e.to_string())?;
    stream.flush().await.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_chunked_payload_accurately() {
        let wire = b"5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
        assert_eq!(try_decode_chunked(wire).unwrap(), Some(b"hello world".to_vec()));
        assert_eq!(try_decode_chunked(b"5\r\nhel").unwrap(), None);
    }
}
