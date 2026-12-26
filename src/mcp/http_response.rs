use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;

/// Kirim respons HTTP/1.1 biner dengan header tambahan dan `Connection: close`.
pub async fn send_bytes_with_headers(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
    content_type: &str,
    extra_headers: &[(&str, &str)],
    body: &[u8],
) -> Result<(), String> {
    let mut head = format!("HTTP/1.1 {code} {reason}\r\nContent-Type: {content_type}\r\n");
    for (k, v) in extra_headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    ));
    stream
        .write_all(head.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    stream.write_all(body).await.map_err(|e| e.to_string())?;
    stream.flush().await.map_err(|e| e.to_string())
}

/// Kirim respons JSON dengan header tambahan.
pub async fn send_json_with_headers(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
    extra_headers: &[(&str, &str)],
    body: &str,
) -> Result<(), String> {
    send_bytes_with_headers(
        stream,
        code,
        reason,
        "application/json",
        extra_headers,
        body.as_bytes(),
    )
    .await
}

/// Kirim respons JSON standar tanpa header tambahan.
pub async fn send_json(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
    body: &str,
) -> Result<(), String> {
    send_json_with_headers(stream, code, reason, &[], body).await
}

/// Kirim respons HTTP/1.1 tanpa body (mis. `202 Accepted` atau `204 No Content`).
pub async fn send_empty(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
) -> Result<(), String> {
    let resp = format!("HTTP/1.1 {code} {reason}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    stream
        .write_all(resp.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    stream.flush().await.map_err(|e| e.to_string())
}

/// Kirim respons `429 Too Many Requests` beserta header `Retry-After`.
pub async fn send_rate_limited(
    stream: &mut TcpStream,
    retry_after_secs: u64,
) -> Result<(), String> {
    let body = format!(
        r#"{{"error":"rate limit terlampaui","retry_after_secs":{retry_after_secs}}}"#
    );
    let resp = format!(
        "HTTP/1.1 429 Too Many Requests\r\n\
         Content-Type: application/json\r\n\
         Retry-After: {retry_after_secs}\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n\
         {body}",
        body.len()
    );
    stream
        .write_all(resp.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    stream.flush().await.map_err(|e| e.to_string())
}
