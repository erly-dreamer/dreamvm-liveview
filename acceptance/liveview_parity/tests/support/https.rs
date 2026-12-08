//! HTTPS requests and WebSocket upgrades over the acceptance TLS client.
//!
//! The wire suite drives Phoenix through one `GET` per TLS stream with a small HTTP/1.1 response parser,
//! and an HTTP-to-WebSocket upgrade returning a [`WsClient`].

use std::path::Path;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::ws::{WsClient, open_tls};

/// A minimal HTTP response: status code and body bytes.
#[derive(Debug)]
pub struct HttpResponse {
    /// The status code from the response line.
    pub status: u16,
    /// The body bytes, undecoded.
    body: Vec<u8>,
}

impl HttpResponse {
    /// The body as UTF-8, replacing invalid sequences rather than failing.
    pub fn body_string(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// Issue `GET path HTTP/1.1` over an established TLS stream and return the
/// status and body. Each probe opens and closes its own connection.
///
/// # Errors
///
/// A description of the failed connect, write, read, or parse step, or of
/// the overall deadline expiring.
pub async fn https_get(
    port: u16,
    path: &str,
    ca_pem: &Path,
    client_cert: &Path,
    client_key: &Path,
) -> Result<HttpResponse, String> {
    let attempt = async {
        let mut stream = open_tls(port, ca_pem, client_cert, client_key).await?;
        let request = format!(
            "GET {path} HTTP/1.1\r\n\
             Host: localhost\r\n\
             User-Agent: dreamvm-liveview-parity/0.1\r\n\
             Accept: */*\r\n\
             Connection: close\r\n\
             \r\n"
        );
        stream
            .write_all(request.as_bytes())
            .await
            .map_err(|e| format!("write request: {e}"))?;
        stream
            .flush()
            .await
            .map_err(|e| format!("flush request: {e}"))?;
        let mut buf = Vec::with_capacity(8192);
        stream
            .read_to_end(&mut buf)
            .await
            .map_err(|e| format!("read response: {e}"))?;
        parse_http_response(&buf)
    };
    // The first request can trigger a cold Phoenix module load.
    match tokio::time::timeout(Duration::from_secs(300), attempt).await {
        Ok(res) => res,
        Err(_) => Err("timed out issuing HTTPS GET".to_string()),
    }
}

/// Parse an HTTP/1.1 response from a raw byte buffer read to EOF. Handles
/// `Content-Length` framing and `Transfer-Encoding: chunked`; if neither
/// header is present, the body is everything after `\r\n\r\n` (the
/// `Connection: close` request we issue makes this safe).
///
/// # Errors
///
/// A description of a response that is not completely framed: a body shorter
/// than its declared length, a malformed or conflicting `Content-Length`, both
/// framings at once, or a chunked body without its terminal chunk and trailer
/// terminator.
fn parse_http_response(buf: &[u8]) -> Result<HttpResponse, String> {
    if buf.is_empty() {
        return Err("server closed the TLS stream without an HTTP response".into());
    }
    let header_end = find_subslice(buf, b"\r\n\r\n").ok_or_else(|| {
        format!(
            "no header terminator (\\r\\n\\r\\n) in {}-byte response; head: {:?}",
            buf.len(),
            String::from_utf8_lossy(&buf[..buf.len().min(200)])
        )
    })?;
    let header_bytes = &buf[..header_end];
    let body_start = header_end + 4;
    let header_str =
        std::str::from_utf8(header_bytes).map_err(|e| format!("non-utf8 headers: {e}"))?;
    let mut lines = header_str.split("\r\n");
    let status_line = lines.next().ok_or_else(|| "empty response".to_string())?;
    let mut parts = status_line.splitn(3, ' ');
    let version = parts.next().ok_or_else(|| "no HTTP version".to_string())?;
    if !matches!(version, "HTTP/1.0" | "HTTP/1.1") {
        return Err(format!("unsupported protocol token {version:?}"));
    }
    let status_str = parts.next().ok_or_else(|| "no status code".to_string())?;
    if status_str.len() != 3 || !status_str.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("status is not three digits: {status_str:?}"));
    }
    let status: u16 = status_str
        .parse()
        .map_err(|e| format!("bad status {status_str}: {e}"))?;

    let mut headers: Vec<(String, String)> = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_string(), value.trim().to_string()));
        }
    }

    // Body framing: prefer Content-Length, then Transfer-Encoding: chunked,
    // then read-to-close. The harness always sends `Connection: close` so the
    // server may pick read-to-close, which is fine here.
    let chunked = headers.iter().any(|(k, v)| {
        k.eq_ignore_ascii_case("Transfer-Encoding") && v.eq_ignore_ascii_case("chunked")
    });
    let content_len = content_length(&headers)?;

    let body_buf = &buf[body_start..];
    let body = match (chunked, content_len) {
        (true, Some(_)) => {
            return Err("both Transfer-Encoding: chunked and Content-Length present".to_string());
        }
        (true, None) => dechunk(body_buf)?,
        (false, Some(len)) => {
            if body_buf.len() < len {
                return Err(format!(
                    "truncated body: Content-Length {len}, received {}",
                    body_buf.len()
                ));
            }
            body_buf[..len].to_vec()
        }
        (false, None) => body_buf.to_vec(),
    };

    Ok(HttpResponse { status, body })
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// The declared `Content-Length`, `None` when absent. Repeated declarations
/// (or a comma list) must all be the same plain decimal number.
fn content_length(headers: &[(String, String)]) -> Result<Option<usize>, String> {
    let mut declared: Option<usize> = None;
    for (_, value) in headers
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("Content-Length"))
    {
        for part in value.split(',').map(str::trim) {
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return Err(format!("invalid Content-Length {value:?}"));
            }
            let len: usize = part
                .parse()
                .map_err(|e| format!("invalid Content-Length {part:?}: {e}"))?;
            if declared.is_some_and(|d| d != len) {
                return Err(format!(
                    "conflicting Content-Length declarations: {value:?}"
                ));
            }
            declared = Some(len);
        }
    }
    Ok(declared)
}

/// Decode an HTTP/1.1 chunked body. The body is complete only once the
/// 0-sized terminal chunk and the blank line ending its trailer section have
/// been read.
fn dechunk(buf: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(buf.len());
    let mut pos = 0;
    loop {
        // Read the size line up to \r\n.
        let line_end = find_subslice(&buf[pos..], b"\r\n")
            .ok_or_else(|| "chunked: missing size CRLF (no terminal chunk)".to_string())?;
        let size_str = std::str::from_utf8(&buf[pos..pos + line_end])
            .map_err(|e| format!("chunked: bad size utf8: {e}"))?;
        // Drop any chunk extension after `;`.
        let size_str = size_str.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_str, 16)
            .map_err(|e| format!("chunked: bad size {size_str}: {e}"))?;
        pos += line_end + 2;
        if size == 0 {
            // Trailer fields, then the blank line that ends the body.
            loop {
                let end = find_subslice(&buf[pos..], b"\r\n")
                    .ok_or_else(|| "chunked: trailer section not terminated".to_string())?;
                pos += end + 2;
                if end == 0 {
                    return Ok(out);
                }
            }
        }
        let end = pos
            .checked_add(size)
            .filter(|end| *end <= buf.len())
            .ok_or_else(|| "chunked: truncated chunk body".to_string())?;
        out.extend_from_slice(&buf[pos..end]);
        pos = end;
        if buf.get(pos..pos + 2) != Some(b"\r\n".as_slice()) {
            return Err("chunked: missing trailing CRLF".to_string());
        }
        pos += 2;
    }
}

/// Perform an HTTP/1.1 -> WebSocket upgrade against `path` on the given
/// port. Returns the established WS client on a 101 response.
///
/// `query` is appended raw (without a leading `?`); pass `""` if none.
///
/// # Errors
///
/// A description of the failed TLS connect or of a non-101 upgrade response.
pub async fn ws_connect(
    port: u16,
    path: &str,
    query: &str,
    ca_pem: &Path,
    client_cert: &Path,
    client_key: &Path,
) -> Result<WsClient, String> {
    // One allowance covers the TCP connect, the TLS handshake and the upgrade.
    let allowance = Duration::from_secs(10);
    let attempt = async {
        let stream = open_tls(port, ca_pem, client_cert, client_key).await?;
        crate::ws::upgrade(
            stream,
            path,
            query,
            "dreamvm-liveview-parity/0.1",
            allowance,
        )
        .await
    };
    tokio::time::timeout(allowance, attempt)
        .await
        .map_err(|_| "timed out connecting and upgrading the WS".to_string())?
}
