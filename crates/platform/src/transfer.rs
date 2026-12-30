//! Local-network (LAN) HTTP server for fast phone-to-PC and PC-to-phone file transfer.
use smooth_core::transfer::{files_json, mobile_page, parse_request_line, safe_filename, unique_name, ReceivedFile, Route, SharedFile};
use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CHUNK: usize = 64 * 1024;

#[derive(Clone, Debug)]
pub enum Event {
    Received(ReceivedFile),
}

pub struct Server {
    pub url: String,
    stop: Arc<AtomicBool>,
    shared: Arc<Mutex<Vec<SharedFile>>>,
    next_id: AtomicU64,
}

impl Server {
    /// Start a temporary LAN transfer server on a free port with a fresh session token.
    pub fn start(on_event: impl Fn(Event) + Send + Sync + 'static) -> Result<Self, String> {
        let ip = lan_ip().ok_or_else(|| "No local network connection found".to_string())?;
        let listener = TcpListener::bind("0.0.0.0:0").map_err(|e| format!("Could not start transfer server: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let _ = listener.set_nonblocking(true);

        let token = make_token(port);
        let url = format!("http://{ip}:{port}/?t={token}");
        let stop = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Mutex::new(Vec::<SharedFile>::new()));
        let on_event = Arc::new(on_event);

        let stop_bg = Arc::clone(&stop);
        let shared_bg = Arc::clone(&shared);
        let token_bg = token.clone();
        crate::util::thread("lan-transfer", move || {
            while !stop_bg.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let shared = Arc::clone(&shared_bg);
                        let token = token_bg.clone();
                        let on_event = Arc::clone(&on_event);
                        crate::util::thread("lan-transfer-conn", move || {
                            handle(stream, &token, &shared, &*on_event);
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(80));
                    }
                    Err(_) => break,
                }
            }
        });

        Ok(Self { url, stop, shared, next_id: AtomicU64::new(1) })
    }

    pub fn add_files(&self, paths: &[String]) -> Vec<SharedFile> {
        let mut guard = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        for raw in paths {
            let p = Path::new(raw);
            let Ok(meta) = fs::metadata(p) else { continue };
            if !meta.is_file() {
                continue;
            }
            if guard.iter().any(|f| f.path.eq_ignore_ascii_case(raw)) {
                continue;
            }
            let name = p.file_name().and_then(|n| n.to_str()).map(safe_filename).unwrap_or_else(|| "file".into());
            let id = self.next_id.fetch_add(1, Ordering::Relaxed);
            guard.push(SharedFile { id, name, path: raw.clone(), size: meta.len() });
        }
        guard.clone()
    }

    pub fn remove_file(&self, id: u64) -> Vec<SharedFile> {
        let mut guard = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        guard.retain(|f| f.id != id);
        guard.clone()
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Destination folder for files uploaded from the phone.
pub fn download_dir() -> PathBuf {
    let base = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .map(|p| p.join("Downloads"))
        .unwrap_or_else(std::env::temp_dir);
    base.join("Smooth Transfer")
}

/// Active LAN IPv4 address on the local router (no packets are sent).
pub fn lan_ip() -> Option<String> {
    for target in ["1.1.1.1:80", "192.168.1.1:80", "10.0.0.1:80"] {
        let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else { continue };
        if sock.connect(target).is_ok() {
            if let Ok(addr) = sock.local_addr() {
                if let IpAddr::V4(v4) = addr.ip() {
                    if !v4.is_loopback() && !v4.is_unspecified() {
                        return Some(v4.to_string());
                    }
                }
            }
        }
    }
    None
}

fn make_token(port: u16) -> String {
    let mut h = DefaultHasher::new();
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos().hash(&mut h);
    std::process::id().hash(&mut h);
    port.hash(&mut h);
    let a = h.finish();
    (a ^ 0x9e37_79b9_7f4a_7c15).hash(&mut h);
    let b = h.finish();
    format!("{a:08x}{b:08x}")[..12].to_string()
}

fn handle(stream: TcpStream, token: &str, shared: &Arc<Mutex<Vec<SharedFile>>>, on_event: &(dyn Fn(Event) + Send + Sync)) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(60)));

    let Ok(mut writer) = stream.try_clone() else { return };
    let mut reader = BufReader::with_capacity(CHUNK, stream);

    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }

    let mut content_len: u64 = 0;
    let mut header = String::new();
    loop {
        header.clear();
        let n = reader.read_line(&mut header).unwrap_or(0);
        if n == 0 || header == "\r\n" || header == "\n" {
            break;
        }
        if let Some((k, v)) = header.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_len = v.trim().parse().unwrap_or(0);
            }
        }
    }

    match parse_request_line(request_line.trim(), token) {
        Route::Index => {
            let body = mobile_page(token);
            let _ = write_response(&mut writer, "200 OK", "text/html; charset=utf-8", body.as_bytes());
        }
        Route::Files => {
            let list = shared.lock().map(|g| g.clone()).unwrap_or_default();
            let body = files_json(&list);
            let _ = write_response(&mut writer, "200 OK", "application/json; charset=utf-8", body.as_bytes());
        }
        Route::Download(id) => {
            let found = shared.lock().ok().and_then(|g| g.iter().find(|f| f.id == id).cloned());
            let Some(item) = found else {
                let _ = write_response(&mut writer, "404 Not Found", "text/plain", b"Not found");
                return;
            };
            let Ok(mut file) = File::open(&item.path) else {
                let _ = write_response(&mut writer, "404 Not Found", "text/plain", b"File missing");
                return;
            };
            let size = file.metadata().map(|m| m.len()).unwrap_or(item.size);
            let safe_disp = item.name.replace('"', "_");
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"{safe_disp}\"\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n"
            );
            if writer.write_all(head.as_bytes()).is_err() {
                return;
            }
            let mut buf = [0u8; CHUNK];
            loop {
                match file.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if writer.write_all(&buf[..n]).is_err() {
                            return;
                        }
                    }
                    Err(_) => return,
                }
            }
            let _ = writer.flush();
        }
        Route::Upload { name } => {
            let dir = download_dir();
            if fs::create_dir_all(&dir).is_err() {
                let _ = write_response(&mut writer, "500 Internal Server Error", "text/plain", b"Cannot create folder");
                return;
            }
            let final_name = unique_name(|cand| dir.join(cand).exists(), &name);
            let dest = dir.join(&final_name);
            let Ok(file) = File::create(&dest) else {
                let _ = write_response(&mut writer, "500 Internal Server Error", "text/plain", b"Cannot create file");
                return;
            };
            let mut out = BufWriter::with_capacity(CHUNK, file);
            let mut limited = reader.take(content_len);
            let mut buf = [0u8; CHUNK];
            let mut written: u64 = 0;
            loop {
                match limited.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if out.write_all(&buf[..n]).is_err() {
                            let _ = fs::remove_file(&dest);
                            let _ = write_response(&mut writer, "500 Internal Server Error", "text/plain", b"Write error");
                            return;
                        }
                        written += n as u64;
                    }
                    Err(_) => {
                        let _ = fs::remove_file(&dest);
                        return;
                    }
                }
            }
            let _ = out.flush();
            let _ = write_response(&mut writer, "200 OK", "text/plain", b"OK");
            on_event(Event::Received(ReceivedFile {
                name: final_name,
                path: dest.to_string_lossy().into_owned(),
                size: written,
            }));
        }
        Route::Unauthorized => {
            let _ = write_response(&mut writer, "403 Forbidden", "text/plain", b"Forbidden");
        }
        Route::NotFound => {
            let _ = write_response(&mut writer, "404 Not Found", "text/plain", b"Not found");
        }
    }
}

fn write_response(w: &mut TcpStream, status: &str, content_type: &str, body: &[u8]) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    w.write_all(head.as_bytes())?;
    w.write_all(body)?;
    w.flush()
}
