//! Pure logic for local-network (LAN) QR file transfer: routing, token checks, filename safety, and the mobile web UI.
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedFile {
    pub id: u64,
    pub name: String,
    pub path: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceivedFile {
    pub name: String,
    pub path: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Index,
    Files,
    Download(u64),
    Upload { name: String },
    Unauthorized,
    NotFound,
}

/// Percent-decode a UTF-8 query parameter value (`+` stays `+` unless encoded as `%20`).
pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Constant-time-ish equality check for session tokens.
fn token_matches(got: &str, expected: &str) -> bool {
    !expected.is_empty() && got.len() == expected.len() && got.bytes().zip(expected.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

/// Parse an HTTP request line (`METHOD /path?query HTTP/1.1`) and validate the session token.
pub fn parse_request_line(line: &str, expected_token: &str) -> Route {
    let mut parts = line.split_whitespace();
    let Some(method) = parts.next() else { return Route::NotFound };
    let Some(target) = parts.next() else { return Route::NotFound };
    let (path, query) = target.split_once('?').unwrap_or((target, ""));

    let mut token = "";
    let mut name = String::new();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        match k {
            "t" => token = v,
            "name" => name = percent_decode(v),
            _ => {}
        }
    }
    if !token_matches(token, expected_token) {
        return Route::Unauthorized;
    }

    match (method, path) {
        ("GET", "/" | "") => Route::Index,
        ("GET", "/files") => Route::Files,
        ("GET", p) if p.starts_with("/download/") => p["/download/".len()..].parse::<u64>().map(Route::Download).unwrap_or(Route::NotFound),
        ("POST", "/upload") => Route::Upload { name: safe_filename(&name) },
        _ => Route::NotFound,
    }
}

/// Strip directory components, control characters, and Windows-illegal filename characters.
pub fn safe_filename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        return "file".into();
    }
    let stem = trimmed.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6" | "COM7" | "COM8" | "COM9" | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9"
    );
    if reserved {
        format!("_{trimmed}")
    } else {
        trimmed.into()
    }
}

/// Pick a non-colliding filename (`photo.jpg` -> `photo (1).jpg`) using the caller's existence check.
pub fn unique_name(exists: impl Fn(&str) -> bool, name: &str) -> String {
    if !exists(name) {
        return name.to_string();
    }
    let p = Path::new(name);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or(name);
    let ext = p.extension().and_then(|s| s.to_str());
    for i in 1..10_000u32 {
        let candidate = match ext {
            Some(e) if !e.is_empty() => format!("{stem} ({i}).{e}"),
            _ => format!("{stem} ({i})"),
        };
        if !exists(&candidate) {
            return candidate;
        }
    }
    format!("{stem}_copy")
}

/// Escape a string for safe inclusion inside a JSON string literal.
pub fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Serialize the list of PC-shared files as JSON for the phone web page.
pub fn files_json(files: &[SharedFile]) -> String {
    let mut out = String::from("[");
    for (i, f) in files.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&format!("{{\"id\":{},\"name\":\"{}\",\"size\":{}}}", f.id, json_escape(&f.name), f.size));
    }
    out.push(']');
    out
}

/// Self-contained mobile-first HTML page served directly over the LAN.
pub fn mobile_page(token: &str) -> String {
    let tok = json_escape(token);
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover">
<title>Smooth Transfer</title>
<style>
:root{{color-scheme:dark light;--bg:#111318;--card:#1b1f27;--line:rgba(255,255,255,.1);--text:#f3f5f8;--dim:#98a2b3;--accent:#4f8cff;--good:#34c759}}
@media(prefers-color-scheme:light){{:root{{--bg:#f4f6fa;--card:#fff;--line:rgba(15,23,42,.1);--text:#101828;--dim:#667085;--accent:#2563eb;--good:#16a34a}}}}
*{{box-sizing:border-box}}body{{margin:0;font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,sans-serif;background:var(--bg);color:var(--text);padding:18px 14px 36px}}
.wrap{{max-width:520px;margin:0 auto;display:flex;flex-direction:column;gap:14px}}
h1{{margin:0;font-size:21px;font-weight:700}}p.sub{{margin:4px 0 0;color:var(--dim);font-size:13px}}
.card{{background:var(--card);border:1px solid var(--line);border-radius:16px;padding:16px}}
.card h2{{margin:0 0 12px;font-size:15px;font-weight:600}}
.pick{{display:flex;align-items:center;justify-content:center;gap:8px;width:100%;padding:14px;border-radius:12px;border:1.5px dashed var(--accent);background:transparent;color:var(--accent);font-size:15px;font-weight:600;cursor:pointer}}
.pick:active{{opacity:.75}}input[type=file]{{display:none}}
.status{{margin-top:12px;font-size:13px;color:var(--dim)}}
.bar{{height:6px;border-radius:99px;background:var(--line);overflow:hidden;margin-top:8px;display:none}}
.bar>div{{height:100%;width:0;background:var(--accent);transition:width .12s linear}}
.list{{display:flex;flex-direction:column;gap:8px}}
.row{{display:flex;align-items:center;justify-content:space-between;gap:10px;padding:10px 12px;border-radius:12px;border:1px solid var(--line)}}
.meta{{min-width:0;flex:1}}.name{{font-size:14px;font-weight:500;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}}
.size{{font-size:12px;color:var(--dim);margin-top:2px}}
.btn{{text-decoration:none;background:var(--accent);color:#fff;padding:8px 13px;border-radius:10px;font-size:13px;font-weight:600;white-space:nowrap}}
.empty{{color:var(--dim);font-size:13px;text-align:center;padding:10px 0}}
.ok{{color:var(--good)}}
</style>
</head>
<body>
<div class="wrap">
  <div><h1>Smooth Transfer</h1><p class="sub">Fast local Wi-Fi transfer</p></div>
  <div class="card">
    <h2>Send to PC</h2>
    <label class="pick" for="f">Choose files, photos, or videos</label>
    <input id="f" type="file" multiple>
    <div class="bar" id="bar"><div id="fill"></div></div>
    <div class="status" id="st">Files save to Downloads / Smooth Transfer</div>
  </div>
  <div class="card">
    <h2>Download from PC</h2>
    <div class="list" id="list"><div class="empty">Loading…</div></div>
  </div>
</div>
<script>
const T="{tok}";
const fmt=b=>b<1024?b+" B":b<1048576?(b/1024).toFixed(1)+" KB":b<1073741824?(b/1048576).toFixed(1)+" MB":(b/1073741824).toFixed(2)+" GB";
const st=document.getElementById("st"),bar=document.getElementById("bar"),fill=document.getElementById("fill"),list=document.getElementById("list");
document.getElementById("f").addEventListener("change",async e=>{{
  const files=[...e.target.files];if(!files.length)return;
  bar.style.display="block";let done=0;
  for(const file of files){{
    await new Promise(res=>{{
      const x=new XMLHttpRequest(),t0=Date.now();
      x.open("POST","/upload?t="+encodeURIComponent(T)+"&name="+encodeURIComponent(file.name));
      x.upload.onprogress=ev=>{{
        if(ev.lengthComputable){{
          const pct=Math.round(ev.loaded/ev.total*100);
          const sec=Math.max((Date.now()-t0)/1000,.1);
          const spd=fmt(ev.loaded/sec)+"/s";
          fill.style.width=pct+"%";
          st.textContent=`Uploading ${{file.name}} (${{pct}}% · ${{spd}})`;
        }}
      }};
      x.onload=()=>{{done++;res();}};
      x.onerror=()=>{{st.textContent="Upload failed for "+file.name;res();}};
      x.send(file);
    }});
  }}
  fill.style.width="100%";
  st.innerHTML=`<span class="ok">Sent ${{done}} file(s) to PC</span>`;
  e.target.value="";
}});
async function load(){{
  try{{
    const r=await fetch("/files?t="+encodeURIComponent(T));
    if(!r.ok)return;
    const files=await r.json();
    if(!files.length){{list.innerHTML='<div class="empty">No files shared from PC yet</div>';return;}}
    list.innerHTML="";
    for(const f of files){{
      const row=document.createElement("div");row.className="row";
      const m=document.createElement("div");m.className="meta";
      const n=document.createElement("div");n.className="name";n.textContent=f.name;
      const s=document.createElement("div");s.className="size";s.textContent=fmt(f.size);
      m.append(n,s);
      const a=document.createElement("a");a.className="btn";a.textContent="Download";
      a.href="/download/"+f.id+"?t="+encodeURIComponent(T);
      row.append(m,a);list.append(row);
    }}
  }}catch(_){{}}
}}
load();setInterval(load,3000);
</script>
</body>
</html>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_requires_matching_token() {
        assert_eq!(parse_request_line("GET /?t=abc123 HTTP/1.1", "abc123"), Route::Index);
        assert_eq!(parse_request_line("GET /?t=wrong HTTP/1.1", "abc123"), Route::Unauthorized);
        assert_eq!(parse_request_line("GET / HTTP/1.1", "abc123"), Route::Unauthorized);
        assert_eq!(parse_request_line("GET /files?t=abc123 HTTP/1.1", "abc123"), Route::Files);
        assert_eq!(parse_request_line("GET /download/42?t=abc123 HTTP/1.1", "abc123"), Route::Download(42));
        assert_eq!(
            parse_request_line("POST /upload?t=abc123&name=hello%20world.png HTTP/1.1", "abc123"),
            Route::Upload { name: "hello world.png".into() }
        );
    }

    #[test]
    fn filename_sanitizes_traversal_and_reserved_names() {
        assert_eq!(safe_filename("../../etc/passwd"), "passwd");
        assert_eq!(safe_filename("C:\\Users\\a\\pic:1?.jpg"), "pic1.jpg");
        assert_eq!(safe_filename("   ...  "), "file");
        assert_eq!(safe_filename("CON.txt"), "_CON.txt");
    }

    #[test]
    fn unique_name_avoids_overwrite() {
        let taken = ["photo.jpg", "photo (1).jpg"];
        assert_eq!(unique_name(|n| taken.contains(&n), "photo.jpg"), "photo (2).jpg");
        assert_eq!(unique_name(|n| taken.contains(&n), "clip.mp4"), "clip.mp4");
    }

    #[test]
    fn files_json_escapes_names() {
        let list = [SharedFile { id: 7, name: "a\"b\\c.txt".into(), path: String::new(), size: 123 }];
        assert_eq!(files_json(&list), r#"[{"id":7,"name":"a\"b\\c.txt","size":123}]"#);
    }
}
