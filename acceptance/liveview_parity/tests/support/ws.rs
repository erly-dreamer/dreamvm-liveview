//! Minimal RFC 6455 WebSocket client over an established TLS stream.
//!
//! The wire harness uses this client to drive both Phoenix endpoints.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use rustls::pki_types::ServerName;
use rustls::{ClientConfig, RootCertStore};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

fn https_client_config(ca_pem: &Path, cert_pem: &Path, key_pem: &Path) -> Option<ClientConfig> {
    let mut roots = RootCertStore::empty();
    let ca_bytes = std::fs::read(ca_pem).ok()?;
    for cert in rustls_pemfile::certs(&mut ca_bytes.as_slice()) {
        roots.add(cert.ok()?).ok()?;
    }
    let cert_bytes = std::fs::read(cert_pem).ok()?;
    let chain: Vec<_> = rustls_pemfile::certs(&mut cert_bytes.as_slice())
        .collect::<Result<_, _>>()
        .ok()?;
    let key_bytes = std::fs::read(key_pem).ok()?;
    let key = rustls_pemfile::private_key(&mut key_bytes.as_slice())
        .ok()
        .flatten()?;
    ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .ok()?
        .with_root_certificates(roots)
        .with_client_auth_cert(chain, key)
        .ok()
}

/// Open a loopback TLS connection with the fixture CA and client certificate.
pub async fn open_tls(
    port: u16,
    ca_pem: &Path,
    client_cert: &Path,
    client_key: &Path,
) -> Result<TlsStream<tokio::net::TcpStream>, String> {
    let config = https_client_config(ca_pem, client_cert, client_key)
        .ok_or("could not build TLS client config")?;
    let connector = TlsConnector::from(Arc::new(config));
    let server_name =
        ServerName::try_from("localhost").map_err(|e| format!("bad server name: {e}"))?;
    let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .map_err(|e| format!("tcp connect: {e}"))?;
    connector
        .connect(server_name, tcp)
        .await
        .map_err(|e| format!("tls handshake: {e}"))
}

/// A WebSocket frame opcode (text/binary/close/ping/pong + continuation).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WsOpcode {
    /// Continuation of a fragmented message.
    Continuation,
    /// UTF-8 text payload.
    Text,
    /// Binary payload.
    Binary,
    /// Connection close.
    Close,
    /// Keepalive ping.
    Ping,
    /// Keepalive pong.
    Pong,
}

impl WsOpcode {
    fn from_byte(b: u8) -> Option<Self> {
        match b & 0x0F {
            0x0 => Some(Self::Continuation),
            0x1 => Some(Self::Text),
            0x2 => Some(Self::Binary),
            0x8 => Some(Self::Close),
            0x9 => Some(Self::Ping),
            0xA => Some(Self::Pong),
            _ => None,
        }
    }

    fn to_byte(self) -> u8 {
        match self {
            Self::Continuation => 0x0,
            Self::Text => 0x1,
            Self::Binary => 0x2,
            Self::Close => 0x8,
            Self::Ping => 0x9,
            Self::Pong => 0xA,
        }
    }
}

/// One received WebSocket frame, already unmasked.
#[derive(Debug)]
pub struct WsFrame {
    /// The frame's opcode.
    pub opcode: WsOpcode,
    /// The frame's payload bytes.
    pub payload: Vec<u8>,
}

impl WsFrame {
    /// The payload as UTF-8, replacing invalid sequences rather than failing.
    pub fn text(&self) -> std::borrow::Cow<'_, str> {
        String::from_utf8_lossy(&self.payload)
    }
}

/// An open WebSocket over TLS.
pub struct WsClient {
    stream: BufReader<TlsStream<tokio::net::TcpStream>>,
    masked_payload: Vec<u8>,
}

impl WsClient {
    /// Observe peer transport closure without responding to protocol frames.
    /// Reads buffered data too, with one timeout and an 8 KiB drain ceiling.
    ///
    /// # Errors
    ///
    /// Returns an error for a timeout, excess trailing data, or an I/O failure
    /// that does not establish EOF or a closed/reset connection.
    pub async fn wait_for_peer_close(&mut self, timeout: Duration) -> Result<(), String> {
        let drain = async {
            let mut received = 0;
            let mut bytes = [0; 1024];
            loop {
                match self.stream.read(&mut bytes).await {
                    Ok(0) => return Ok(()),
                    Ok(count) => {
                        received += count;
                        if received >= 8192 {
                            return Err("peer close exceeded 8 KiB trailing data".into());
                        }
                    }
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::UnexpectedEof
                                | std::io::ErrorKind::ConnectionReset
                                | std::io::ErrorKind::ConnectionAborted
                        ) =>
                    {
                        return Ok(());
                    }
                    Err(error) => return Err(format!("peer close read: {error}")),
                }
            }
        };
        tokio::time::timeout(timeout, drain)
            .await
            .map_err(|_| "timed out waiting for peer close".to_owned())?
    }

    /// Send a TEXT frame with the given payload.
    ///
    /// # Errors
    ///
    /// Returns the failing I/O step as a string.
    pub async fn send_text(&mut self, payload: &str) -> Result<(), String> {
        self.send_frame(WsOpcode::Text, payload.as_bytes()).await
    }

    /// Send one FIN frame with the given opcode and payload. Client frames are
    /// masked per RFC 6455 with a fixed mask: the value does not matter as long
    /// as it XORs both ways.
    ///
    /// # Errors
    ///
    /// Returns the failing I/O step as a string.
    pub async fn send_frame(&mut self, opcode: WsOpcode, payload: &[u8]) -> Result<(), String> {
        let mut header = [0u8; 14];
        header[0] = 0x80 | opcode.to_byte();
        let mask_bit = 0x80;
        let len = payload.len();
        let header_len = if len < 126 {
            header[1] = mask_bit | len as u8;
            2
        } else if len <= u16::MAX as usize {
            header[1] = mask_bit | 126;
            header[2..4].copy_from_slice(&(len as u16).to_be_bytes());
            4
        } else {
            header[1] = mask_bit | 127;
            header[2..10].copy_from_slice(&(len as u64).to_be_bytes());
            10
        };
        let mask: [u8; 4] = [0xA5, 0x5A, 0x3C, 0xC3];
        header[header_len..header_len + mask.len()].copy_from_slice(&mask);
        let header_total = header_len + mask.len();
        self.masked_payload.clear();
        self.masked_payload
            .extend_from_slice(&header[..header_total]);
        let payload_offset = self.masked_payload.len();
        self.masked_payload.extend_from_slice(payload);
        for (i, byte) in self.masked_payload[payload_offset..].iter_mut().enumerate() {
            *byte ^= mask[i & 3];
        }
        self.stream
            .write_all(&self.masked_payload)
            .await
            .map_err(|e| format!("ws write frame: {e}"))?;
        self.stream
            .flush()
            .await
            .map_err(|e| format!("ws flush: {e}"))?;
        Ok(())
    }

    /// Read one frame. Auto-responds to PING with PONG (so the server's
    /// keepalive does not disrupt a long wait).
    ///
    /// # Errors
    ///
    /// Returns the failing I/O step as a string, or a timeout message.
    pub async fn read_frame(&mut self, timeout: Duration) -> Result<WsFrame, String> {
        let attempt = async {
            loop {
                let frame = self.read_frame_raw().await?;
                if frame.opcode == WsOpcode::Ping {
                    self.send_frame(WsOpcode::Pong, &frame.payload).await?;
                    continue;
                }
                return Ok::<WsFrame, String>(frame);
            }
        };
        match tokio::time::timeout(timeout, attempt).await {
            Ok(res) => res,
            Err(_) => Err("timed out waiting for WS frame".to_string()),
        }
    }

    async fn read_frame_raw(&mut self) -> Result<WsFrame, String> {
        let mut hdr = [0u8; 2];
        self.stream
            .read_exact(&mut hdr)
            .await
            .map_err(|e| format!("ws read header: {e}"))?;
        let opcode = WsOpcode::from_byte(hdr[0])
            .ok_or_else(|| format!("ws unknown opcode {:#x}", hdr[0]))?;
        let masked = hdr[1] & 0x80 != 0;
        let mut len = (hdr[1] & 0x7F) as usize;
        if len == 126 {
            let mut ext = [0u8; 2];
            self.stream
                .read_exact(&mut ext)
                .await
                .map_err(|e| format!("ws read len16: {e}"))?;
            len = u16::from_be_bytes(ext) as usize;
        } else if len == 127 {
            let mut ext = [0u8; 8];
            self.stream
                .read_exact(&mut ext)
                .await
                .map_err(|e| format!("ws read len64: {e}"))?;
            len = u64::from_be_bytes(ext) as usize;
        }
        let mask: Option<[u8; 4]> = if masked {
            let mut m = [0u8; 4];
            self.stream
                .read_exact(&mut m)
                .await
                .map_err(|e| format!("ws read mask: {e}"))?;
            Some(m)
        } else {
            None
        };
        let mut payload = vec![0u8; len];
        if len > 0 {
            self.stream
                .read_exact(&mut payload)
                .await
                .map_err(|e| format!("ws read payload: {e}"))?;
            if let Some(m) = mask {
                for (i, b) in payload.iter_mut().enumerate() {
                    *b ^= m[i & 3];
                }
            }
        }
        Ok(WsFrame { opcode, payload })
    }
}

/// Upgrade a loopback TLS stream to a Phoenix WebSocket.
pub async fn upgrade(
    mut stream: TlsStream<tokio::net::TcpStream>,
    path: &str,
    query: &str,
    user_agent: &str,
    timeout: Duration,
) -> Result<WsClient, String> {
    let attempt = async {
        // A static base64-encoded 16-byte client nonce (RFC 6455 section 4.1).
        // The server must answer with the RFC 6455 accept digest of this key.
        let key = "dGhlIHNhbXBsZSBub25jZQ==";
        let request_path = if query.is_empty() {
            path.to_string()
        } else {
            format!("{path}?{query}")
        };
        let request = format!(
            "GET {request_path} HTTP/1.1\r\n\
             Host: localhost\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: {key}\r\n\
             Sec-WebSocket-Version: 13\r\n\
             Sec-WebSocket-Protocol: phoenix\r\n\
             User-Agent: {user_agent}\r\n\
             \r\n"
        );
        stream
            .write_all(request.as_bytes())
            .await
            .map_err(|e| format!("ws upgrade write: {e}"))?;
        stream
            .flush()
            .await
            .map_err(|e| format!("ws upgrade flush: {e}"))?;

        let mut stream = BufReader::new(stream);
        let header = read_until_double_crlf(&mut stream).await?;
        let header_str = std::str::from_utf8(&header)
            .map_err(|e| format!("ws upgrade non-utf8 headers: {e}"))?;
        check_upgrade_response(header_str)?;
        Ok::<WsClient, String>(WsClient {
            stream,
            masked_payload: Vec::new(),
        })
    };
    match tokio::time::timeout(timeout, attempt).await {
        Ok(res) => res,
        Err(_) => Err("timed out on WS upgrade".to_string()),
    }
}

/// The `Sec-WebSocket-Accept` value RFC 6455 section 1.3 derives from the
/// fixed request key sent by [`upgrade`].
const EXPECTED_ACCEPT: &str = "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=";

/// Require a `101 Switching Protocols` response carrying the websocket
/// upgrade, connection and accept headers for the fixed request key.
fn check_upgrade_response(header_str: &str) -> Result<(), String> {
    let mut lines = header_str.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let mut parts = status_line.split(' ');
    let version_ok = matches!(parts.next(), Some("HTTP/1.1"));
    if !version_ok || parts.next() != Some("101") {
        return Err(format!(
            "ws upgrade not accepted: status line {status_line:?}; headers {header_str:?}"
        ));
    }
    let header = |name: &str| {
        lines
            .clone()
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.trim().eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim().to_owned())
    };
    let upgrade_ok = header("upgrade").is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
    let connection_ok = header("connection").is_some_and(|v| {
        v.split(',')
            .any(|t| t.trim().eq_ignore_ascii_case("upgrade"))
    });
    let accept_ok = header("sec-websocket-accept").as_deref() == Some(EXPECTED_ACCEPT);
    if upgrade_ok && connection_ok && accept_ok {
        Ok(())
    } else {
        Err(format!(
            "ws upgrade response lacks a valid upgrade/connection/accept header: {header_str:?}"
        ))
    }
}

/// Read through `\r\n\r\n`, returning the preceding bytes while retaining any
/// buffered WebSocket frame bytes. Bounded so a misbehaving peer cannot exhaust
/// memory.
async fn read_until_double_crlf(
    stream: &mut BufReader<TlsStream<tokio::net::TcpStream>>,
) -> Result<Vec<u8>, String> {
    let mut buf: Vec<u8> = Vec::with_capacity(1024);
    loop {
        let available = stream
            .fill_buf()
            .await
            .map_err(|e| format!("ws upgrade header read: {e}"))?;
        if available.is_empty() {
            return Err("server closed TLS stream during WS upgrade".to_string());
        }
        let mut consumed = 0;
        let mut complete = false;
        for byte in available {
            buf.push(*byte);
            consumed += 1;
            if buf.ends_with(b"\r\n\r\n") {
                complete = true;
                break;
            }
            if buf.len() > 16 * 1024 {
                return Err("ws upgrade headers too large".to_string());
            }
        }
        stream.consume(consumed);
        if complete {
            buf.truncate(buf.len() - 4);
            return Ok(buf);
        }
    }
}
