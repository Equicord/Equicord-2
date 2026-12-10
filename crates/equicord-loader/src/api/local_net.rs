// Strict localhost-only UDP datagram & RFC 6455 WebSocket client for desktop companion
// bridges (XSOverlay, OrbolayBridge, MusicControls Tidal WS). Zero external crate deps.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

const MAX_FRAME_BYTES: usize = 1 << 20; // 1 MiB safety cap per WS frame
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

pub type EventSink = Arc<dyn Fn(u64, &str, Value) + Send + Sync>;

struct WsConn {
    owner: String,
    stream: Arc<Mutex<TcpStream>>,
    closed: Arc<AtomicBool>,
}

#[derive(Default)]
struct SocketRegistry {
    sockets: HashMap<u64, WsConn>,
    owner_gens: HashMap<String, u64>,
}

static NEXT_WS_ID: AtomicU64 = AtomicU64::new(1);
static SOCKETS: Mutex<Option<SocketRegistry>> = Mutex::new(None);

fn with_registry<R>(f: impl FnOnce(&mut SocketRegistry) -> R) -> R {
    let mut guard = SOCKETS.lock().unwrap_or_else(|e| e.into_inner());
    let reg = guard.get_or_insert_with(SocketRegistry::default);
    f(reg)
}

fn is_owner_cancelled(owner: &str, gen: u64) -> bool {
    with_registry(|r| r.owner_gens.get(owner).copied().unwrap_or(0) != gen)
}

fn parse_localhost_ws_url(url: &str) -> Result<(SocketAddr, String, String), String> {
    let rest = url
        .trim()
        .strip_prefix("ws://")
        .ok_or_else(|| "localSocket only supports ws://localhost or ws://127.0.0.1 URLs".to_owned())?;
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if !path.starts_with('/') || path.chars().any(|c| c.is_whitespace() || c.is_ascii_control()) {
        return Err("invalid path in local ws URL".to_owned());
    }
    let (host, port_str) = if let Some(bracketed) = authority.strip_prefix('[') {
        let end = bracketed.find(']').ok_or("invalid IPv6 host in ws URL")?;
        let h = &bracketed[..end];
        let p = bracketed[end + 1..]
            .strip_prefix(':')
            .ok_or("port is required in local ws URL")?;
        (h, p)
    } else {
        authority
            .rsplit_once(':')
            .ok_or("port is required in local ws URL")?
    };
    let port: u16 = port_str.parse().map_err(|_| "invalid port number")?;
    if port == 0 {
        return Err("port must be >= 1".to_owned());
    }
    let ip: IpAddr = match host.to_ascii_lowercase().as_str() {
        "localhost" | "127.0.0.1" => IpAddr::V4(Ipv4Addr::LOCALHOST),
        "::1" => IpAddr::V6(Ipv6Addr::LOCALHOST),
        _ => return Err("localSocket refuses non-localhost hosts".to_owned()),
    };
    Ok((SocketAddr::new(ip, port), format!("{host}:{port}"), path.to_owned()))
}

pub fn send_udp(port: u16, payload: &[u8]) -> Result<usize, String> {
    if port == 0 {
        return Err("UDP port must be >= 1".to_owned());
    }
    if payload.len() > 65_000 {
        return Err("UDP payload exceeds safe datagram size".to_owned());
    }
    let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|e| e.to_string())?;
    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
    sock.send_to(payload, addr).map_err(|e| e.to_string())
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 0x3f) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 0x3f) as usize] as char } else { '=' });
    }
    out
}

fn write_client_frame(stream: &mut TcpStream, opcode: u8, payload: &[u8]) -> std::io::Result<()> {
    let mut header = Vec::with_capacity(14);
    header.push(0x80 | (opcode & 0x0f));
    let len = payload.len();
    if len < 126 {
        header.push(0x80 | (len as u8));
    } else if len <= u16::MAX as usize {
        header.push(0x80 | 126);
        header.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        header.push(0x80 | 127);
        header.extend_from_slice(&(len as u64).to_be_bytes());
    }
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0x5a5a_1234);
    let mask = seed.to_ne_bytes();
    header.extend_from_slice(&mask);
    stream.write_all(&header)?;
    let masked: Vec<u8> = payload
        .iter()
        .enumerate()
        .map(|(i, b)| b ^ mask[i & 3])
        .collect();
    stream.write_all(&masked)?;
    stream.flush()
}

enum FrameRead {
    Frame(u8, Vec<u8>),
    Idle,
    Closed,
}

fn read_server_frame(stream: &mut TcpStream) -> std::io::Result<FrameRead> {
    let mut head = [0u8; 2];
    loop {
        match stream.read(&mut head[..1]) {
            Ok(0) => return Ok(FrameRead::Closed),
            Ok(1) => break,
            Ok(_) => unreachable!(),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                return Ok(FrameRead::Idle);
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::UnexpectedEof
                        | std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::BrokenPipe
                ) =>
            {
                return Ok(FrameRead::Closed);
            }
            Err(e) => return Err(e),
        }
    }
    // Any timeout or EOF after reading the first header byte indicates a partial/desynced frame.
    stream.read_exact(&mut head[1..2])?;
    let opcode = head[0] & 0x0f;
    let masked = (head[1] & 0x80) != 0;
    let mut len = u64::from(head[1] & 0x7f);
    if len == 126 {
        let mut ext = [0u8; 2];
        stream.read_exact(&mut ext)?;
        len = u64::from(u16::from_be_bytes(ext));
    } else if len == 127 {
        let mut ext = [0u8; 8];
        stream.read_exact(&mut ext)?;
        len = u64::from_be_bytes(ext);
    }
    if len as usize > MAX_FRAME_BYTES {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "ws frame too large"));
    }
    let mask = if masked {
        let mut m = [0u8; 4];
        stream.read_exact(&mut m)?;
        Some(m)
    } else {
        None
    };
    let mut buf = vec![0u8; len as usize];
    if len > 0 {
        stream.read_exact(&mut buf)?;
    }
    if let Some(m) = mask {
        for (i, b) in buf.iter_mut().enumerate() {
            *b ^= m[i & 3];
        }
    }
    Ok(FrameRead::Frame(opcode, buf))
}

pub fn connect_ws(owner: &str, url: &str, sink: EventSink) -> Result<u64, String> {
    let (addr, host_header, path) = parse_localhost_ws_url(url)?;
    let id = NEXT_WS_ID.fetch_add(1, Ordering::Relaxed);
    let owner_owned = owner.to_owned();
    let gen = with_registry(|r| r.owner_gens.get(owner).copied().unwrap_or(0));

    std::thread::spawn(move || {
        let emit = |event: &str, payload: Value| {
            if !is_owner_cancelled(&owner_owned, gen) {
                sink(id, event, payload);
            }
        };
        if is_owner_cancelled(&owner_owned, gen) {
            return;
        }
        let Ok(mut stream) = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) else {
            emit("error", json!({ "message": format!("failed to connect to {addr}") }));
            emit("close", json!({ "code": 1006 }));
            return;
        };
        if is_owner_cancelled(&owner_owned, gen) {
            let _ = stream.shutdown(std::net::Shutdown::Both);
            return;
        }
        let _ = stream.set_read_timeout(Some(CONNECT_TIMEOUT));
        let _ = stream.set_write_timeout(Some(CONNECT_TIMEOUT));

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
            .to_le_bytes();
        let ws_key = base64_encode(&nonce);
        let req = format!(
            "GET {path} HTTP/1.1\r\nHost: {host_header}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {ws_key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        if stream.write_all(req.as_bytes()).is_err() || stream.flush().is_err() {
            emit("error", json!({ "message": "failed to write WebSocket handshake" }));
            emit("close", json!({ "code": 1006 }));
            return;
        }

        // Read HTTP 101 response headers
        let mut resp = Vec::with_capacity(512);
        let mut byte = [0u8; 1];
        while resp.len() < 8192 {
            if is_owner_cancelled(&owner_owned, gen) {
                let _ = stream.shutdown(std::net::Shutdown::Both);
                return;
            }
            match stream.read(&mut byte) {
                Ok(1) => {
                    resp.push(byte[0]);
                    if resp.ends_with(b"\r\n\r\n") {
                        break;
                    }
                }
                _ => {
                    emit("error", json!({ "message": "WebSocket handshake failed" }));
                    emit("close", json!({ "code": 1006 }));
                    return;
                }
            }
        }
        if !resp.ends_with(b"\r\n\r\n") {
            emit("error", json!({ "message": "WebSocket handshake headers too large" }));
            emit("close", json!({ "code": 1006 }));
            return;
        }
        let resp_str = String::from_utf8_lossy(&resp);
        if !resp_str.starts_with("HTTP/1.1 101") && !resp_str.starts_with("HTTP/1.0 101") {
            emit("error", json!({ "message": "WebSocket upgrade rejected" }));
            emit("close", json!({ "code": 1006 }));
            return;
        }

        let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
        let Ok(mut reader) = stream.try_clone() else {
            emit("error", json!({ "message": "failed to clone socket" }));
            emit("close", json!({ "code": 1006 }));
            return;
        };

        let closed = Arc::new(AtomicBool::new(false));
        let writer = Arc::new(Mutex::new(stream));
        let inserted = with_registry(|r| {
            if r.owner_gens.get(&owner_owned).copied().unwrap_or(0) != gen {
                return false;
            }
            r.sockets.insert(
                id,
                WsConn {
                    owner: owner_owned.clone(),
                    stream: writer.clone(),
                    closed: closed.clone(),
                },
            );
            true
        });
        if !inserted {
            if let Ok(mut w) = writer.lock() {
                let _ = write_client_frame(&mut w, 0x8, &[]);
                let _ = w.shutdown(std::net::Shutdown::Both);
            }
            return;
        }
        emit("open", json!({}));

        while !closed.load(Ordering::Acquire) {
            match read_server_frame(&mut reader) {
                Ok(FrameRead::Idle) => continue,
                Ok(FrameRead::Frame(0x1, data)) => {
                    let text = String::from_utf8_lossy(&data).into_owned();
                    emit("message", json!({ "data": text }));
                }
                Ok(FrameRead::Frame(0x9, ping)) => {
                    if let Ok(mut w) = writer.lock() {
                        let _ = write_client_frame(&mut w, 0xA, &ping);
                    }
                }
                Ok(FrameRead::Frame(0x8, _)) | Ok(FrameRead::Closed) => break,
                Ok(FrameRead::Frame(_, _)) => {}
                Err(_) => break,
            }
        }

        closed.store(true, Ordering::Release);
        with_registry(|r| {
            r.sockets.remove(&id);
        });
        emit("close", json!({ "code": 1000 }));
    });

    Ok(id)
}

pub fn send_ws(owner: &str, id: u64, text: &str) -> Result<(), String> {
    let stream = with_registry(|r| {
        r.sockets
            .get(&id)
            .filter(|c| c.owner == owner && !c.closed.load(Ordering::Acquire))
            .map(|c| c.stream.clone())
    })
    .ok_or_else(|| "local WebSocket is not open".to_owned())?;
    let mut guard = stream.lock().map_err(|_| "socket lock poisoned".to_owned())?;
    write_client_frame(&mut guard, 0x1, text.as_bytes()).map_err(|e| e.to_string())
}

pub fn close_ws(owner: &str, id: u64) -> bool {
    let removed = with_registry(|r| {
        if r.sockets.get(&id).is_some_and(|c| c.owner == owner) {
            r.sockets.remove(&id)
        } else {
            None
        }
    });
    if let Some(conn) = removed {
        conn.closed.store(true, Ordering::Release);
        if let Ok(mut w) = conn.stream.lock() {
            let _ = write_client_frame(&mut w, 0x8, &[]);
            let _ = w.shutdown(std::net::Shutdown::Both);
        }
        true
    } else {
        false
    }
}

pub fn clear_owner(owner: &str) {
    let conns: Vec<WsConn> = with_registry(|r| {
        let gen = r.owner_gens.entry(owner.to_owned()).or_insert(0);
        *gen = gen.wrapping_add(1);
        let ids: Vec<u64> = r
            .sockets
            .iter()
            .filter_map(|(id, c)| (c.owner == owner).then_some(*id))
            .collect();
        ids.into_iter().filter_map(|id| r.sockets.remove(&id)).collect()
    });
    for conn in conns {
        conn.closed.store(true, Ordering::Release);
        if let Ok(mut w) = conn.stream.lock() {
            let _ = write_client_frame(&mut w, 0x8, &[]);
            let _ = w.shutdown(std::net::Shutdown::Both);
        }
    }
}

#[cfg(test)]
pub fn active_count() -> usize {
    with_registry(|r| r.sockets.len())
}
