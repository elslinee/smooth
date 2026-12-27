//! Local control link for Aeri (YouTube Music desktop app) via its opt-in
//! `ws://127.0.0.1:26540` remote WebSocket server.
//!
//! No external WebSocket crate is needed: this implements a minimal RFC 6455
//! client over `std::net::TcpStream` with zero auth and no `Origin` header
//! (Aeri rejects browser `Origin` headers).
use crate::Post;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

pub const PORT: u16 = 26540;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub connected: bool,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub liked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    Like,
    Prev,
    Next,
}

impl Cmd {
    fn json(self) -> &'static str {
        match self {
            Self::Like => r#"{"cmd":"like"}"#,
            Self::Prev => r#"{"cmd":"prev"}"#,
            Self::Next => r#"{"cmd":"next"}"#,
        }
    }
}

pub fn start(post: Post<Status>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    crate::util::thread("aeri", move || run(rx, post));
    tx
}

fn run(rx: Receiver<Cmd>, post: Post<Status>) {
    let addr: SocketAddr = ([127, 0, 0, 1], PORT).into();
    let mut last = Status::default();
    loop {
        if let Ok(mut stream) = connect_ws(addr) {
            let mut buf = Vec::with_capacity(8192);
            let mut alive = true;
            let mut pending = Vec::new();
            while alive {
                loop {
                    match rx.try_recv() {
                        Ok(cmd) => pending.push(cmd),
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => return,
                    }
                }
                for cmd in pending.drain(..) {
                    if write_frame(&mut stream, 0x1, cmd.json().as_bytes()).is_err() {
                        alive = false;
                        break;
                    }
                }
                if !alive {
                    break;
                }
                let mut tmp = [0u8; 4096];
                match stream.read(&mut tmp) {
                    Ok(0) => alive = false,
                    Ok(n) => {
                        buf.extend_from_slice(&tmp[..n]);
                        while let Some((opcode, payload)) = take_frame(&mut buf) {
                            match opcode {
                                0x1 => {
                                    if let Ok(text) = std::str::from_utf8(&payload) {
                                        if let Some(status) = parse_status(text) {
                                            if status != last {
                                                last = status.clone();
                                                post(status);
                                            }
                                        }
                                    }
                                }
                                0x9 => {
                                    let _ = write_frame(&mut stream, 0xA, &payload);
                                }
                                0x8 => {
                                    alive = false;
                                    break;
                                }
                                _ => {}
                            }
                        }
                    }
                    Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                    Err(_) => alive = false,
                }
            }
            if last.connected {
                last = Status::default();
                post(last.clone());
            }
        }
        // Sleep in small slices so disconnecting or quitting exits promptly.
        let until = Instant::now() + Duration::from_secs(3);
        while Instant::now() < until {
            match rx.recv_timeout(Duration::from_millis(250)) {
                Ok(_) => {} // Drop commands sent while Aeri is unreachable.
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

fn connect_ws(addr: SocketAddr) -> std::io::Result<TcpStream> {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(500))?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(1000)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    let req = format!(
        "GET / HTTP/1.1\r\n\
         Host: 127.0.0.1:{PORT}\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
         Sec-WebSocket-Version: 13\r\n\r\n"
    );
    stream.write_all(req.as_bytes())?;
    let mut head = Vec::with_capacity(512);
    let mut byte = [0u8; 1];
    while head.len() < 4096 {
        if stream.read(&mut byte)? == 0 {
            return Err(std::io::Error::new(ErrorKind::UnexpectedEof, "closed during handshake"));
        }
        head.push(byte[0]);
        if head.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let text = std::str::from_utf8(&head).map_err(|_| std::io::Error::new(ErrorKind::InvalidData, "bad handshake"))?;
    if !text.starts_with("HTTP/1.1 101") {
        return Err(std::io::Error::new(ErrorKind::ConnectionRefused, "upgrade rejected"));
    }
    let _ = stream.set_read_timeout(Some(Duration::from_millis(150)));
    Ok(stream)
}

fn write_frame(stream: &mut TcpStream, opcode: u8, payload: &[u8]) -> std::io::Result<()> {
    let mut frame = Vec::with_capacity(14 + payload.len());
    frame.push(0x80 | opcode);
    let mask = [0x37u8, 0xFA, 0x21, 0x3D];
    let len = payload.len();
    if len <= 125 {
        frame.push(0x80 | len as u8);
    } else if len <= u16::MAX as usize {
        frame.push(0x80 | 126);
        frame.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        frame.push(0x80 | 127);
        frame.extend_from_slice(&(len as u64).to_be_bytes());
    }
    frame.extend_from_slice(&mask);
    for (i, b) in payload.iter().enumerate() {
        frame.push(b ^ mask[i & 3]);
    }
    stream.write_all(&frame)?;
    stream.flush()
}

fn take_frame(buf: &mut Vec<u8>) -> Option<(u8, Vec<u8>)> {
    if buf.len() < 2 {
        return None;
    }
    let opcode = buf[0] & 0x0F;
    let masked = (buf[1] & 0x80) != 0;
    let mut len = (buf[1] & 0x7F) as usize;
    let mut pos = 2;
    if len == 126 {
        if buf.len() < pos + 2 {
            return None;
        }
        len = u16::from_be_bytes([buf[pos], buf[pos + 1]]) as usize;
        pos += 2;
    } else if len == 127 {
        if buf.len() < pos + 8 {
            return None;
        }
        let wide = u64::from_be_bytes([buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3], buf[pos + 4], buf[pos + 5], buf[pos + 6], buf[pos + 7]]);
        len = usize::try_from(wide).ok()?;
        pos += 8;
    }
    let mask = if masked {
        if buf.len() < pos + 4 {
            return None;
        }
        let m = [buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]];
        pos += 4;
        Some(m)
    } else {
        None
    };
    if buf.len() < pos + len {
        return None;
    }
    let mut payload = buf[pos..pos + len].to_vec();
    if let Some(m) = mask {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= m[i & 3];
        }
    }
    buf.drain(..pos + len);
    Some((opcode, payload))
}

fn json_bool(s: &str, key: &str) -> Option<bool> {
    let needle = format!(r#""{key}":"#);
    let idx = s.find(&needle)?;
    let rest = s[idx + needle.len()..].trim_start();
    if rest.starts_with("true") {
        Some(true)
    } else if rest.starts_with("false") {
        Some(false)
    } else {
        None
    }
}

fn json_str(s: &str, key: &str) -> Option<String> {
    let needle = format!(r#""{key}":"#);
    let idx = s.find(&needle)?;
    let rest = s[idx + needle.len()..].trim_start();
    let rest = rest.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    let mut hex = String::with_capacity(4);
                    for _ in 0..4 {
                        hex.push(chars.next()?);
                    }
                    if let Ok(code) = u32::from_str_radix(&hex, 16) {
                        if let Some(c) = char::from_u32(code) {
                            out.push(c);
                        }
                    }
                }
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
    None
}

pub fn parse_status(json: &str) -> Option<Status> {
    let liked = json_bool(json, "liked")?;
    let playing = json_bool(json, "playing").unwrap_or(false);
    let title = json_str(json, "title").unwrap_or_default();
    let artist = json_str(json, "artist").unwrap_or_default();
    Some(Status { connected: true, title, artist, playing, liked })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_aeri_snapshot() {
        let sample = r#"{"id":"abc","title":"Song \"One\"","artist":"Artist","playing":true,"liked":true,"disliked":false}"#;
        let s = parse_status(sample).unwrap();
        assert!(s.connected);
        assert_eq!(s.title, r#"Song "One""#);
        assert_eq!(s.artist, "Artist");
        assert!(s.playing);
        assert!(s.liked);
    }

    #[test]
    fn rejects_non_snapshot() {
        assert_eq!(parse_status(r#"{"hello":"world"}"#), None);
    }
}
