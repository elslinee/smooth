//! Official Discord Desktop local RPC client over `\\.\pipe\discord-ipc-0..9`.
//!
//! Tracks the active voice call (channel/DM name, participants, who is speaking,
//! mute/deafen state) and sends instant Mute, Deafen, and Disconnect commands.
//! Requires a free Discord Developer Portal application (`client_id` + `client_secret`,
//! redirect URI set to loopback 127.0.0.1). The OAuth2 token is cached in `discord.json`.
use crate::Post;
use serde_json::{json, Value};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

const REDIRECT_HOST: &str = "127.0.0.1";
const API_HOST: &str = "discord.com";
const CDN_HOST: &str = "cdn.discordapp.com";
const TOKEN_PATH: &str = "/api/oauth2/token";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub avatar: String,
    pub mute: bool,
    pub deaf: bool,
    pub speaking: bool,
}

impl Member {
    /// Cache key uniquely identifying this user's current avatar.
    pub fn avatar_key(&self) -> Option<String> {
        (!self.avatar.is_empty()).then(|| format!("{}:{}", self.id, self.avatar))
    }

    /// Small PNG avatar URL from Discord's CDN.
    pub fn avatar_url(&self) -> Option<String> {
        if self.avatar.is_empty() {
            return None;
        }
        Some(format!("https://{CDN_HOST}/avatars/{}/{}.png?size=64", self.id, self.avatar))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub connected: bool,
    pub authed: bool,
    pub udp_call: bool,
    pub self_id: String,
    pub channel_id: Option<String>,
    pub channel: String,
    pub mute: bool,
    pub deaf: bool,
    pub members: Vec<Member>,
    pub error: String,
}

impl Status {
    pub fn in_call(&self) -> bool {
        self.authed && self.channel_id.is_some()
    }

    /// Name to display for the call: channel name, or the other participant(s) in a DM call.
    pub fn title(&self) -> String {
        if !self.channel.is_empty() {
            return self.channel.clone();
        }
        let others: Vec<&str> = self.members.iter().filter(|m| m.id != self.self_id).map(|m| m.name.as_str()).collect();
        match others.as_slice() {
            [] => "Discord".to_string(),
            [one] => (*one).to_string(),
            [first, rest @ ..] => format!("{first} +{}", rest.len()),
        }
    }

    /// Member currently speaking, preferring someone other than self.
    pub fn speaker_member(&self) -> Option<&Member> {
        self.members.iter().find(|m| m.speaking && m.id != self.self_id).or_else(|| self.members.iter().find(|m| m.speaking))
    }

    /// Name of the member currently speaking, preferring someone other than self.
    pub fn speaker(&self) -> Option<&str> {
        self.speaker_member().map(|m| m.name.as_str())
    }

    /// The member whose avatar best represents this call: active speaker, or the other person in a DM call.
    pub fn featured_member(&self) -> Option<&Member> {
        self.speaker_member().or_else(|| self.members.iter().find(|m| m.id != self.self_id)).or_else(|| self.members.first())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cmd {
    Configure { client_id: String, client_secret: String },
    ToggleMute,
    ToggleDeafen,
    Disconnect,
}

enum Event {
    Cmd(Cmd),
    Frame(u32, Value),
    Closed,
}

pub fn start(post: Post<Status>, client_id: String, client_secret: String) -> Sender<Cmd> {
    let (tx, rx) = channel();
    crate::util::thread("discord", move || run(rx, post, client_id, client_secret));
    tx
}

fn token_path() -> PathBuf {
    crate::util::data_dir().join("discord.json")
}

#[derive(Clone, Default)]
struct SavedToken {
    client_id: String,
    access_token: String,
    refresh_token: String,
}

fn load_token(client_id: &str) -> Option<SavedToken> {
    let text = fs::read_to_string(token_path()).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let id = v.get("client_id")?.as_str()?;
    if id != client_id {
        return None;
    }
    let access_token = v.get("access_token")?.as_str()?.to_string();
    let refresh_token = v.get("refresh_token").and_then(Value::as_str).unwrap_or("").to_string();
    if access_token.is_empty() {
        return None;
    }
    Some(SavedToken { client_id: id.to_string(), access_token, refresh_token })
}

fn save_token(t: &SavedToken) {
    let path = token_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let body = json!({
        "client_id": t.client_id,
        "access_token": t.access_token,
        "refresh_token": t.refresh_token,
    });
    let _ = fs::write(path, body.to_string());
}

fn clear_token() {
    let _ = fs::remove_file(token_path());
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn token_endpoint() -> String {
    format!("https://{API_HOST}{TOKEN_PATH}")
}

fn redirect_uri() -> String {
    format!("http://{REDIRECT_HOST}")
}

fn exchange_code(client_id: &str, client_secret: &str, code: &str) -> Result<SavedToken, String> {
    let body = format!(
        "client_id={}&client_secret={}&grant_type=authorization_code&code={}&redirect_uri={}",
        url_encode(client_id),
        url_encode(client_secret),
        url_encode(code),
        url_encode(&redirect_uri()),
    );
    let resp = crate::web::post_form(&token_endpoint(), &body).map_err(|e| e.message())?;
    parse_token_response(client_id, &resp)
}

fn refresh_access(client_id: &str, client_secret: &str, refresh_token: &str) -> Result<SavedToken, String> {
    let body = format!("client_id={}&client_secret={}&grant_type=refresh_token&refresh_token={}", url_encode(client_id), url_encode(client_secret), url_encode(refresh_token),);
    let resp = crate::web::post_form(&token_endpoint(), &body).map_err(|e| e.message())?;
    parse_token_response(client_id, &resp)
}

fn parse_token_response(client_id: &str, resp: &str) -> Result<SavedToken, String> {
    let v: Value = serde_json::from_str(resp).map_err(|_| "Invalid token response".to_string())?;
    let access_token = v.get("access_token").and_then(Value::as_str).ok_or_else(|| "Missing access token".to_string())?.to_string();
    let refresh_token = v.get("refresh_token").and_then(Value::as_str).unwrap_or("").to_string();
    Ok(SavedToken { client_id: client_id.to_string(), access_token, refresh_token })
}

pub fn encode_frame(op: u32, body: &Value) -> Vec<u8> {
    let bytes = body.to_string().into_bytes();
    let mut out = Vec::with_capacity(8 + bytes.len());
    out.extend_from_slice(&op.to_le_bytes());
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&bytes);
    out
}

fn write_ipc(pipe: &mut File, op: u32, body: &Value) -> std::io::Result<()> {
    pipe.write_all(&encode_frame(op, body))?;
    pipe.flush()
}

fn read_ipc(pipe: &mut File) -> Option<(u32, Value)> {
    let mut head = [0u8; 8];
    pipe.read_exact(&mut head).ok()?;
    let op = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
    let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
    if len == 0 || len > (2 << 20) {
        return None;
    }
    let mut buf = vec![0u8; len];
    pipe.read_exact(&mut buf).ok()?;
    let v: Value = serde_json::from_slice(&buf).ok()?;
    Some((op, v))
}

fn pipe_available(pipe: &File) -> Result<usize, ()> {
    use std::os::windows::io::AsRawHandle;
    extern "system" {
        fn PeekNamedPipe(
            h_named_pipe: *mut std::ffi::c_void,
            lp_buffer: *mut std::ffi::c_void,
            n_buffer_size: u32,
            lp_bytes_read: *mut u32,
            lp_total_bytes_avail: *mut u32,
            lp_bytes_left_this_message: *mut u32,
        ) -> i32;
    }
    let mut avail = 0u32;
    let ok = unsafe { PeekNamedPipe(pipe.as_raw_handle(), std::ptr::null_mut(), 0, std::ptr::null_mut(), &mut avail, std::ptr::null_mut()) };
    if ok == 0 {
        Err(())
    } else {
        Ok(avail as usize)
    }
}

fn open_pipe() -> Option<File> {
    (0..10).find_map(|i| OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\discord-ipc-{i}")).ok())
}

fn run(cmd_rx: Receiver<Cmd>, post: Post<Status>, mut client_id: String, mut client_secret: String) {
    let (ev_tx, ev_rx) = channel::<Event>();
    let fwd_tx = ev_tx.clone();
    crate::util::thread("discord-cmd", move || {
        while let Ok(c) = cmd_rx.recv() {
            if fwd_tx.send(Event::Cmd(c)).is_err() {
                break;
            }
        }
    });

    let mut last = Status::default();
    let mut publish = |s: &Status| {
        if *s != last {
            last = s.clone();
            post(s.clone());
        }
    };

    loop {
        while client_id.trim().is_empty() || client_secret.trim().is_empty() {
            publish(&Status { udp_call: voice_udp_active(), ..Default::default() });
            match ev_rx.recv_timeout(Duration::from_millis(1500)) {
                Ok(Event::Cmd(Cmd::Configure { client_id: id, client_secret: sec })) => {
                    client_id = id.trim().to_string();
                    client_secret = sec.trim().to_string();
                }
                Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }

        let Some(mut pipe) = open_pipe() else {
            publish(&Status { udp_call: voice_udp_active(), ..Default::default() });
            match ev_rx.recv_timeout(Duration::from_millis(1500)) {
                Ok(Event::Cmd(Cmd::Configure { client_id: id, client_secret: sec })) => {
                    client_id = id.trim().to_string();
                    client_secret = sec.trim().to_string();
                }
                Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            continue;
        };

        let mut st = Status { connected: true, ..Default::default() };
        let mut nonce = 0u64;
        let mut sub_channel: Option<String> = None;
        let mut tried_refresh = false;
        let mut pending_auth_code = false;
        let mut last_udp = std::time::Instant::now() - Duration::from_secs(2);

        let next_nonce = |n: &mut u64| -> String {
            *n += 1;
            format!("sm-{n}")
        };

        if write_ipc(&mut pipe, 0, &json!({ "v": 1, "client_id": client_id })).is_err() {
            publish(&Status::default());
            std::thread::sleep(Duration::from_secs(2));
            continue;
        }
        publish(&st);

        let mut reconnect = false;
        while !reconnect {
            if !st.authed && last_udp.elapsed() >= Duration::from_millis(1500) {
                last_udp = std::time::Instant::now();
                st.udp_call = voice_udp_active();
                publish(&st);
            }

            let ev: Event = match pipe_available(&pipe) {
                Err(()) => Event::Closed,
                Ok(n) if n >= 8 => match read_ipc(&mut pipe) {
                    Some((op, val)) => Event::Frame(op, val),
                    None => Event::Closed,
                },
                Ok(_) => match ev_rx.recv_timeout(Duration::from_millis(80)) {
                    Ok(e) => e,
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => return,
                },
            };

            match ev {
                Event::Closed => break,
                Event::Cmd(Cmd::Configure { client_id: id, client_secret: sec }) => {
                    let id = id.trim().to_string();
                    let sec = sec.trim().to_string();
                    if id != client_id || sec != client_secret {
                        client_id = id;
                        client_secret = sec;
                        clear_token();
                        reconnect = true;
                    }
                }
                Event::Cmd(cmd) => {
                    if !st.authed {
                        continue;
                    }
                    let req = match cmd {
                        Cmd::ToggleMute => {
                            let mute = !st.mute;
                            json!({
                                "cmd": "SET_VOICE_SETTINGS",
                                "args": { "mute": mute },
                                "nonce": next_nonce(&mut nonce),
                            })
                        }
                        Cmd::ToggleDeafen => {
                            let deaf = !st.deaf;
                            json!({
                                "cmd": "SET_VOICE_SETTINGS",
                                "args": { "deaf": deaf },
                                "nonce": next_nonce(&mut nonce),
                            })
                        }
                        Cmd::Disconnect => json!({
                            "cmd": "SELECT_VOICE_CHANNEL",
                            "args": { "channel_id": Value::Null },
                            "nonce": next_nonce(&mut nonce),
                        }),
                        Cmd::Configure { .. } => unreachable!(),
                    };
                    if write_ipc(&mut pipe, 1, &req).is_err() {
                        break;
                    }
                }
                Event::Frame(op, v) => {
                    if op == 2 {
                        break;
                    }
                    if op == 3 {
                        let _ = write_ipc(&mut pipe, 4, &v);
                        continue;
                    }
                    let cmd_name = v.get("cmd").and_then(Value::as_str).unwrap_or("");
                    let evt = v.get("evt").and_then(Value::as_str).unwrap_or("");
                    let data = v.get("data").unwrap_or(&Value::Null);

                    if evt == "ERROR" {
                        let msg = data.get("message").and_then(Value::as_str).unwrap_or("Discord RPC error");
                        if cmd_name == "AUTHENTICATE" {
                            if !tried_refresh {
                                tried_refresh = true;
                                if let Some(saved) = load_token(&client_id).filter(|t| !t.refresh_token.is_empty()) {
                                    if let Ok(fresh) = refresh_access(&client_id, &client_secret, &saved.refresh_token) {
                                        save_token(&fresh);
                                        let req = json!({
                                            "cmd": "AUTHENTICATE",
                                            "args": { "access_token": fresh.access_token },
                                            "nonce": next_nonce(&mut nonce),
                                        });
                                        let _ = write_ipc(&mut pipe, 1, &req);
                                        continue;
                                    }
                                }
                            }
                            clear_token();
                            if !pending_auth_code {
                                pending_auth_code = true;
                                let req = json!({
                                    "cmd": "AUTHORIZE",
                                    "args": {
                                        "client_id": client_id,
                                        "scopes": ["rpc", "rpc.voice.read", "rpc.voice.write"],
                                    },
                                    "nonce": next_nonce(&mut nonce),
                                });
                                let _ = write_ipc(&mut pipe, 1, &req);
                            }
                        } else {
                            st.error = msg.to_string();
                            publish(&st);
                        }
                        continue;
                    }

                    match (cmd_name, evt) {
                        ("DISPATCH", "READY") => {
                            if let Some(id) = data.pointer("/user/id").and_then(Value::as_str) {
                                st.self_id = id.to_string();
                            }
                            st.error.clear();
                            if let Some(saved) = load_token(&client_id) {
                                let req = json!({
                                    "cmd": "AUTHENTICATE",
                                    "args": { "access_token": saved.access_token },
                                    "nonce": next_nonce(&mut nonce),
                                });
                                let _ = write_ipc(&mut pipe, 1, &req);
                            } else if !pending_auth_code {
                                pending_auth_code = true;
                                let req = json!({
                                    "cmd": "AUTHORIZE",
                                    "args": {
                                        "client_id": client_id,
                                        "scopes": ["rpc", "rpc.voice.read", "rpc.voice.write"],
                                    },
                                    "nonce": next_nonce(&mut nonce),
                                });
                                let _ = write_ipc(&mut pipe, 1, &req);
                            }
                        }
                        ("AUTHORIZE", _) => {
                            pending_auth_code = false;
                            if let Some(code) = data.get("code").and_then(Value::as_str) {
                                match exchange_code(&client_id, &client_secret, code) {
                                    Ok(tok) => {
                                        save_token(&tok);
                                        let req = json!({
                                            "cmd": "AUTHENTICATE",
                                            "args": { "access_token": tok.access_token },
                                            "nonce": next_nonce(&mut nonce),
                                        });
                                        let _ = write_ipc(&mut pipe, 1, &req);
                                    }
                                    Err(e) => {
                                        st.error = e;
                                        publish(&st);
                                    }
                                }
                            }
                        }
                        ("AUTHENTICATE", _) => {
                            st.authed = true;
                            st.udp_call = false;
                            st.error.clear();
                            if let Some(id) = data.pointer("/user/id").and_then(Value::as_str) {
                                st.self_id = id.to_string();
                            }
                            for ev in ["VOICE_CHANNEL_SELECT", "VOICE_SETTINGS_UPDATE"] {
                                let req = json!({
                                    "cmd": "SUBSCRIBE",
                                    "evt": ev,
                                    "args": {},
                                    "nonce": next_nonce(&mut nonce),
                                });
                                let _ = write_ipc(&mut pipe, 1, &req);
                            }
                            let _ = write_ipc(&mut pipe, 1, &json!({ "cmd": "GET_VOICE_SETTINGS", "args": {}, "nonce": next_nonce(&mut nonce) }));
                            let _ = write_ipc(&mut pipe, 1, &json!({ "cmd": "GET_SELECTED_VOICE_CHANNEL", "args": {}, "nonce": next_nonce(&mut nonce) }));
                            publish(&st);
                        }
                        ("GET_VOICE_SETTINGS", _) | ("SET_VOICE_SETTINGS", _) | ("DISPATCH", "VOICE_SETTINGS_UPDATE") => {
                            apply_voice_settings(&mut st, data);
                            publish(&st);
                        }
                        ("DISPATCH", "VOICE_CHANNEL_SELECT") => {
                            let new_id = data.get("channel_id").and_then(Value::as_str).map(str::to_string);
                            if new_id.is_none() {
                                sync_channel_subs(&mut pipe, &mut sub_channel, None, &mut nonce);
                                st.channel_id = None;
                                st.channel.clear();
                                st.members.clear();
                                publish(&st);
                            } else {
                                let _ = write_ipc(&mut pipe, 1, &json!({ "cmd": "GET_SELECTED_VOICE_CHANNEL", "args": {}, "nonce": next_nonce(&mut nonce) }));
                            }
                        }
                        ("GET_SELECTED_VOICE_CHANNEL", _) => {
                            apply_selected_channel(&mut st, data);
                            sync_channel_subs(&mut pipe, &mut sub_channel, st.channel_id.clone(), &mut nonce);
                            publish(&st);
                        }
                        ("DISPATCH", "VOICE_STATE_CREATE") | ("DISPATCH", "VOICE_STATE_UPDATE") => {
                            apply_member_upsert(&mut st, data);
                            publish(&st);
                        }
                        ("DISPATCH", "VOICE_STATE_DELETE") => {
                            if let Some(id) = data.pointer("/user/id").and_then(Value::as_str) {
                                st.members.retain(|m| m.id != id);
                                publish(&st);
                            }
                        }
                        ("DISPATCH", "SPEAKING_START") => {
                            if let Some(id) = data.get("user_id").and_then(Value::as_str) {
                                if let Some(m) = st.members.iter_mut().find(|m| m.id == id) {
                                    m.speaking = true;
                                    publish(&st);
                                }
                            }
                        }
                        ("DISPATCH", "SPEAKING_STOP") => {
                            if let Some(id) = data.get("user_id").and_then(Value::as_str) {
                                if let Some(m) = st.members.iter_mut().find(|m| m.id == id) {
                                    m.speaking = false;
                                    publish(&st);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        publish(&Status::default());
        std::thread::sleep(Duration::from_secs(2));
    }
}

fn sync_channel_subs(pipe: &mut File, current: &mut Option<String>, next: Option<String>, nonce: &mut u64) {
    if *current == next {
        return;
    }
    let events = ["VOICE_STATE_CREATE", "VOICE_STATE_UPDATE", "VOICE_STATE_DELETE", "SPEAKING_START", "SPEAKING_STOP"];
    if let Some(old) = current.take() {
        for ev in events {
            *nonce += 1;
            let req = json!({
                "cmd": "UNSUBSCRIBE",
                "evt": ev,
                "args": { "channel_id": old },
                "nonce": format!("sm-{nonce}"),
            });
            let _ = write_ipc(pipe, 1, &req);
        }
    }
    if let Some(id) = next {
        for ev in events {
            *nonce += 1;
            let req = json!({
                "cmd": "SUBSCRIBE",
                "evt": ev,
                "args": { "channel_id": id },
                "nonce": format!("sm-{nonce}"),
            });
            let _ = write_ipc(pipe, 1, &req);
        }
        *current = Some(id);
    }
}

pub fn apply_voice_settings(st: &mut Status, data: &Value) {
    if let Some(m) = data.get("mute").and_then(Value::as_bool) {
        st.mute = m;
    }
    if let Some(d) = data.get("deaf").and_then(Value::as_bool) {
        st.deaf = d;
    }
}

fn parse_member(v: &Value) -> Option<Member> {
    let user = v.get("user")?;
    let id = user.get("id")?.as_str()?.to_string();
    let avatar = user.get("avatar").and_then(Value::as_str).unwrap_or("").to_string();
    let name = v
        .get("nick")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| user.get("global_name").and_then(Value::as_str).filter(|s| !s.is_empty()))
        .or_else(|| user.get("username").and_then(Value::as_str))
        .unwrap_or("User")
        .to_string();
    let vs = v.get("voice_state");
    let mute = vs.and_then(|x| x.get("self_mute")).and_then(Value::as_bool).unwrap_or(false)
        || vs.and_then(|x| x.get("mute")).and_then(Value::as_bool).unwrap_or(false)
        || v.get("mute").and_then(Value::as_bool).unwrap_or(false);
    let deaf = vs.and_then(|x| x.get("self_deaf")).and_then(Value::as_bool).unwrap_or(false) || vs.and_then(|x| x.get("deaf")).and_then(Value::as_bool).unwrap_or(false);
    Some(Member { id, name, avatar, mute, deaf, speaking: false })
}

fn is_discord_process(name: &str) -> bool {
    matches!(name.to_ascii_lowercase().as_str(), "discord.exe" | "discordptb.exe" | "discordcanary.exe" | "vesktop.exe" | "legcord.exe")
}

/// Detect an active Discord voice/video call without OAuth by checking whether
/// a Discord process owns an ephemeral IPv4 UDP socket.
pub fn voice_udp_active() -> bool {
    use std::ffi::c_void;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::NetworkManagement::IpHelper::{GetExtendedUdpTable, MIB_UDPROW_OWNER_PID, MIB_UDPTABLE_OWNER_PID, UDP_TABLE_OWNER_PID};
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};

    let mut pids = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return false };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            let end = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            let name = String::from_utf16_lossy(&e.szExeFile[..end]);
            if is_discord_process(&name) {
                pids.push(e.th32ProcessID);
            }
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    if pids.is_empty() {
        return false;
    }

    const AF_INET: u32 = 2;
    let mut size = 0u32;
    let _ = unsafe { GetExtendedUdpTable(None, &mut size, false, AF_INET, UDP_TABLE_OWNER_PID, 0) };
    if size < size_of::<MIB_UDPTABLE_OWNER_PID>() as u32 {
        return false;
    }
    let mut buf = Vec::<u32>::new();
    let mut ok = false;
    for _ in 0..3 {
        let words = (size as usize + 256).div_ceil(size_of::<u32>());
        buf.resize(words, 0);
        let mut cap = (buf.len() * size_of::<u32>()) as u32;
        let rc = unsafe { GetExtendedUdpTable(Some(buf.as_mut_ptr() as *mut c_void), &mut cap, false, AF_INET, UDP_TABLE_OWNER_PID, 0) };
        if rc == 0 {
            ok = true;
            break;
        }
        size = cap.max(size.saturating_mul(2));
    }
    if !ok || buf.is_empty() {
        return false;
    }
    let count = buf[0] as usize;
    let bytes_len = buf.len() * size_of::<u32>();
    let max_rows = bytes_len.saturating_sub(size_of::<u32>()) / size_of::<MIB_UDPROW_OWNER_PID>();
    let rows = unsafe { std::slice::from_raw_parts(buf.as_ptr().add(1) as *const MIB_UDPROW_OWNER_PID, count.min(max_rows)) };
    for row in rows {
        if pids.contains(&row.dwOwningPid) {
            let port = u16::from_be(row.dwLocalPort as u16);
            if port >= 1024 && port != 5353 && port != 1900 {
                return true;
            }
        }
    }
    false
}

pub fn apply_selected_channel(st: &mut Status, data: &Value) {
    if data.is_null() {
        st.channel_id = None;
        st.channel.clear();
        st.members.clear();
        return;
    }
    st.channel_id = data.get("id").and_then(Value::as_str).map(str::to_string);
    let kind = data.get("type").and_then(Value::as_u64).unwrap_or(2);
    st.channel = if kind == 1 { String::new() } else { data.get("name").and_then(Value::as_str).unwrap_or("").to_string() };
    st.members.clear();
    if let Some(arr) = data.get("voice_states").and_then(Value::as_array) {
        for item in arr {
            if let Some(m) = parse_member(item) {
                st.members.push(m);
            }
        }
    }
}

pub fn apply_member_upsert(st: &mut Status, data: &Value) {
    let Some(mut m) = parse_member(data) else { return };
    if let Some(existing) = st.members.iter_mut().find(|x| x.id == m.id) {
        m.speaking = existing.speaking;
        *existing = m;
    } else {
        st.members.push(m);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_ipc_frame_with_little_endian_header() {
        let f = encode_frame(0, &json!({ "v": 1 }));
        assert_eq!(&f[0..4], &0u32.to_le_bytes());
        assert_eq!(u32::from_le_bytes([f[4], f[5], f[6], f[7]]) as usize, f.len() - 8);
    }

    #[test]
    fn parses_voice_channel_and_dm_title() {
        let mut st = Status { connected: true, authed: true, self_id: "1".into(), ..Default::default() };
        apply_selected_channel(
            &mut st,
            &json!({
                "id": "99",
                "type": 1,
                "name": "",
                "voice_states": [
                    { "user": { "id": "1", "username": "me" }, "voice_state": { "self_mute": false, "self_deaf": false } },
                    { "user": { "id": "2", "global_name": "Omar", "username": "omar99" }, "voice_state": { "self_mute": true, "self_deaf": false } }
                ]
            }),
        );
        assert!(st.in_call());
        assert_eq!(st.title(), "Omar");
        assert_eq!(st.members.len(), 2);
        assert!(st.members[1].mute);
    }

    #[test]
    fn prefers_other_speaker_over_self() {
        let st = Status {
            connected: true,
            authed: true,
            self_id: "1".into(),
            channel_id: Some("99".into()),
            channel: "General".into(),
            members: vec![
                Member { id: "1".into(), name: "Me".into(), avatar: String::new(), mute: false, deaf: false, speaking: true },
                Member { id: "2".into(), name: "Sara".into(), avatar: "abc".into(), mute: false, deaf: false, speaking: true },
            ],
            ..Default::default()
        };
        assert_eq!(st.title(), "General");
        assert_eq!(st.speaker(), Some("Sara"));
        assert_eq!(st.featured_member().and_then(Member::avatar_key).as_deref(), Some("2:abc"));
    }

    #[test]
    #[ignore]
    fn debug_udp_detection() {
        eprintln!("voice_udp_active = {}", voice_udp_active());
    }
}
