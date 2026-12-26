use crate::mcp::http_chunked::read_chunked_body;
pub use crate::mcp::http_chunked::try_decode_chunked;
pub use crate::mcp::http_response::{
    send_bytes_with_headers, send_empty, send_json, send_json_with_headers, send_rate_limited,
};
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::net::TcpStream;

pub const MAX_HEADER_BYTES: usize = 16 * 1024;
pub const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_HEADERS: usize = 96;
pub const READ_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug)]
pub struct ParsedHttpRequest {
    pub method: String,
    pub path: String,
    pub peer_ip: Option<String>,
    pub auth_header: Option<String>,
    pub cookie_header: Option<String>,
    pub origin_header: Option<String>,
    pub forwarded_proto: Option<String>,
    pub session_id: Option<String>,
    pub body: Vec<u8>,
}

/// Baca 1 HTTP/1.1 request dengan batas timeout, batas ukuran, 96 slot header, dan dukungan `chunked`.
pub async fn read_http_request(
    stream: &mut TcpStream,
) -> Result<Option<ParsedHttpRequest>, String> {
    let peer_ip = stream.peer_addr().ok().map(|a| a.ip().to_string());
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    let header_end = tokio::time::timeout(READ_TIMEOUT, async {
        loop {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                return Ok::<Option<usize>, String>(Some(pos + 4));
            }
            if buf.len() >= MAX_HEADER_BYTES {
                let _ = send_json(
                    stream,
                    431,
                    "Header Too Large",
                    r#"{"error":"header terlalu besar"}"#,
                )
                .await;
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

    let Some(header_end) = header_end else {
        return Ok(None);
    };

    let mut headers = [httparse::EMPTY_HEADER; MAX_HEADERS];
    let mut parsed = httparse::Request::new(&mut headers);
    match parsed.parse(&buf[..header_end]) {
        Ok(httparse::Status::Complete(_)) => {}
        _ => {
            let _ = send_json(
                stream,
                400,
                "Bad Request",
                r#"{"error":"HTTP request tidak valid"}"#,
            )
            .await;
            return Ok(None);
        }
    }

    let method = parsed.method.unwrap_or("").to_string();
    let path = parsed.path.unwrap_or("/").to_string();
    let mut content_len: Option<usize> = None;
    let mut has_transfer_encoding = false;
    let mut is_chunked = false;
    let mut auth_header: Option<String> = None;
    let mut cookie_header: Option<String> = None;
    let mut origin_header: Option<String> = None;
    let mut forwarded_proto: Option<String> = None;
    let mut session_id: Option<String> = None;

    for h in parsed.headers.iter() {
        let Ok(val) = std::str::from_utf8(h.value) else {
            continue;
        };
        let val = val.trim();
        if h.name.eq_ignore_ascii_case("content-length") {
            let Ok(parsed_len) = val.parse::<usize>() else {
                let _ = send_json(stream, 400, "Bad Request", r#"{"error":"Content-Length tidak valid"}"#).await;
                return Ok(None);
            };
            if let Some(prev) = content_len && prev != parsed_len {
                let _ = send_json(stream, 400, "Bad Request", r#"{"error":"Content-Length ganda tidak konsisten"}"#).await;
                return Ok(None);
            }
            content_len = Some(parsed_len);
        } else if h.name.eq_ignore_ascii_case("transfer-encoding") {
            has_transfer_encoding = true;
            let low = val.to_ascii_lowercase();
            if low == "chunked" {
                is_chunked = true;
            } else {
                let _ = send_json(stream, 400, "Bad Request", r#"{"error":"Transfer-Encoding tidak didukung"}"#).await;
                return Ok(None);
            }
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

    if has_transfer_encoding && content_len.is_some() {
        let _ = send_json(
            stream,
            400,
            "Bad Request",
            r#"{"error":"kombinasi Transfer-Encoding dan Content-Length ditolak"}"#,
        )
        .await;
        return Ok(None);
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
        let content_len = content_len.unwrap_or(0);
        if content_len > MAX_BODY_BYTES {
            let _ = send_json(
                stream,
                413,
                "Payload Too Large",
                r#"{"error":"body melebihi 2 MB"}"#,
            )
            .await;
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
        if raw_body.len() < content_len {
            let _ = send_json(
                stream,
                400,
                "Bad Request",
                r#"{"error":"body terpotong sebelum memenuhi Content-Length"}"#,
            )
            .await;
            return Ok(None);
        }
        raw_body.truncate(content_len);
        raw_body
    };

    Ok(Some(ParsedHttpRequest {
        method,
        path,
        peer_ip,
        auth_header,
        cookie_header,
        origin_header,
        forwarded_proto,
        session_id,
        body,
    }))
}
