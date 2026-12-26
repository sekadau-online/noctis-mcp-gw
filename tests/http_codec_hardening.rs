use noctis_mcp_gw::mcp::http_codec::{
    MAX_BODY_BYTES, MAX_HEADER_BYTES, read_http_request, try_decode_chunked,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

async fn roundtrip_raw(raw: &[u8]) -> (Option<Vec<u8>>, String) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let req = read_http_request(&mut sock).await.unwrap();
        req.map(|r| r.body)
    });

    let mut client = TcpStream::connect(addr).await.unwrap();
    client.write_all(raw).await.unwrap();
    client.shutdown().await.unwrap();
    let mut resp = Vec::new();
    let _ = client.read_to_end(&mut resp).await;
    let body = srv.await.unwrap();
    (body, String::from_utf8_lossy(&resp).to_string())
}

#[tokio::test]
async fn rejects_http_smuggling_and_malformed_framing() {
    // 1. Kombinasi Content-Length + Transfer-Encoding (CL.TE smuggling) wajib 400
    let (body, resp) = roundtrip_raw(
        b"POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Length: 5\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
    )
    .await;
    assert!(body.is_none());
    assert!(resp.starts_with("HTTP/1.1 400"), "{resp}");

    // 2. Content-Length ganda berbeda wajib 400
    let (body, resp) = roundtrip_raw(
        b"POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Length: 4\r\nContent-Length: 8\r\n\r\ntest",
    )
    .await;
    assert!(body.is_none());
    assert!(resp.starts_with("HTTP/1.1 400"), "{resp}");

    // 3. Content-Length non-numerik/negatif wajib 400 (bukan diam-diam jadi 0)
    for bad in ["abc", "-5", "+4"] {
        let req = format!("POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Length: {bad}\r\n\r\n");
        let (body, resp) = roundtrip_raw(req.as_bytes()).await;
        assert!(body.is_none());
        assert!(resp.starts_with("HTTP/1.1 400"), "bad={bad} resp={resp}");
    }

    // 4. Transfer-Encoding selain chunked wajib ditolak
    let (body, resp) = roundtrip_raw(
        b"POST /mcp HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: gzip\r\n\r\nabc",
    )
    .await;
    assert!(body.is_none());
    assert!(resp.starts_with("HTTP/1.1 400"), "{resp}");

    // 5. Body terpotong sebelum memenuhi Content-Length wajib 400
    let (body, resp) = roundtrip_raw(
        b"POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Length: 10\r\n\r\n123",
    )
    .await;
    assert!(body.is_none());
    assert!(resp.starts_with("HTTP/1.1 400"), "{resp}");

    // 6. Content-Length > MAX_BODY_BYTES wajib 413
    let too_big = format!(
        "POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n",
        MAX_BODY_BYTES + 1
    );
    let (body, resp) = roundtrip_raw(too_big.as_bytes()).await;
    assert!(body.is_none());
    assert!(resp.starts_with("HTTP/1.1 413"), "{resp}");

    // 7. Header > MAX_HEADER_BYTES wajib 431
    let huge_hdr = format!(
        "GET /health HTTP/1.1\r\nHost: localhost\r\nX-Pad: {}\r\n\r\n",
        "a".repeat(MAX_HEADER_BYTES + 64)
    );
    let (body, resp) = roundtrip_raw(huge_hdr.as_bytes()).await;
    assert!(body.is_none());
    assert!(resp.starts_with("HTTP/1.1 431"), "{resp}");

    // 8. Request line rusak wajib 400
    let (body, resp) = roundtrip_raw(b"NOT_AN_HTTP_LINE\r\n\r\n").await;
    assert!(body.is_none());
    assert!(resp.starts_with("HTTP/1.1 400"), "{resp}");
}

#[tokio::test]
async fn accepts_valid_chunked_with_extensions_and_trailers() {
    let raw = b"POST /mcp HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\n\r\n\
                5;ext=1\r\nhello\r\n\
                6\r\n world\r\n\
                0\r\nX-Checksum: ok\r\n\r\n";
    let (body, resp) = roundtrip_raw(raw).await;
    assert_eq!(body.as_deref(), Some(b"hello world".as_slice()), "resp={resp}");
}

#[test]
fn chunked_decoder_rejects_malformed_and_survives_adversarial_corpus() {
    // Tanda '+' di hex harus ditolak
    assert!(try_decode_chunked(b"+5\r\nhello\r\n0\r\n\r\n").is_err());
    // Ukuran kosong harus ditolak
    assert!(try_decode_chunked(b"\r\nhello\r\n0\r\n\r\n").is_err());
    // Overflow ukuran chunk harus 413 / 400
    assert!(try_decode_chunked(b"ffffffffffffffff\r\nhello\r\n").is_err());
    // Delimiter setelah payload bukan CRLF
    assert!(try_decode_chunked(b"5\r\nhelloXX0\r\n\r\n").is_err());
    // Terminator setelah 0\r\n bukan CRLF dan bukan trailer valid
    assert!(try_decode_chunked(b"0\r\ngarbage\n").is_err());
    // Non-UTF8 di ukuran chunk
    assert!(try_decode_chunked(b"\xff\xfe\r\n").is_err());
    // Trailer terlalu besar (>4096 B) wajib ditolak
    let mut big_trailer = b"0\r\n".to_vec();
    big_trailer.extend(std::iter::repeat_n(b'a', 4100));
    assert!(try_decode_chunked(&big_trailer).is_err());

    // Corpus fuzz deterministik: pastikan tidak pernah panic pada input acak/terpotong
    let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
    let alphabet = b"0123456789abcdefABCDEF\r\n;+-:XYZ \x00\xff";
    for case in 0..500usize {
        let len = (case % 96) + 1;
        let mut buf = Vec::with_capacity(len);
        for _ in 0..len {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let idx = ((state >> 33) as usize) % alphabet.len();
            buf.push(alphabet[idx]);
        }
        let _ = try_decode_chunked(&buf);
    }
}
