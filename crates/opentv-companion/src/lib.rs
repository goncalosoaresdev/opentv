use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteCommand {
    Up,
    Down,
    Left,
    Right,
    Select,
    Back,
    ToggleInspector,
}

#[derive(Debug, Clone)]
pub enum CompanionEvent {
    Remote(RemoteCommand),
    SetWallpaper(String),
    ClearWallpaper,
    PairCredentials {
        service: String,
        url: String,
        token: String,
    },
}

/// Lightweight, zero-bloat LAN HTTP server powering the Phone Companion QR experience.
pub struct CompanionServer {
    url: String,
    port: u16,
    rx: Receiver<CompanionEvent>,
    shutdown: Arc<AtomicBool>,
}

impl CompanionServer {
    /// Starts the companion web server on `preferred_port` (falls back to an ephemeral port if busy).
    pub fn start(preferred_port: u16, upload_dir: PathBuf) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("0.0.0.0", preferred_port))
            .or_else(|_| TcpListener::bind(("0.0.0.0", 0)))?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;

        let host_ip = local_ip_address::local_ip()
            .map(|ip| ip.to_string())
            .unwrap_or_else(|_| "127.0.0.1".to_string());
        let url = format!("http://{host_ip}:{port}");

        let (tx, rx) = mpsc::channel();
        let shutdown = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&shutdown);
        let _ = fs::create_dir_all(&upload_dir);

        thread::Builder::new()
            .name("opentv-companion".into())
            .spawn(move || {
                while !stop_flag.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let tx_clone = tx.clone();
                            let dir_clone = upload_dir.clone();
                            thread::spawn(move || {
                                let _ = handle_connection(stream, &tx_clone, &dir_clone);
                            });
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(std::time::Duration::from_millis(25));
                        }
                        Err(_) => {
                            thread::sleep(std::time::Duration::from_millis(50));
                        }
                    }
                }
            })?;

        Ok(Self {
            url,
            port,
            rx,
            shutdown,
        })
    }

    /// URL encoded into `<qr-code :value="$companion_url" />` for instant phone scanning.
    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Non-blocking drain of pending events from connected phones.
    pub fn poll_events(&self) -> Vec<CompanionEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            out.push(ev);
        }
        out
    }
}

impl Drop for CompanionServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
    }
}

#[derive(Deserialize)]
struct RemotePayload {
    key: String,
}

#[derive(Deserialize)]
struct PairPayload {
    service: String,
    url: String,
    token: String,
}

#[derive(Deserialize)]
struct WallpaperUrlPayload {
    url: String,
}

fn handle_connection(
    mut stream: TcpStream,
    tx: &Sender<CompanionEvent>,
    upload_dir: &std::path::Path,
) -> std::io::Result<()> {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));

    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }

    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/");

    let mut content_length: usize = 0;
    let mut content_type = String::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line)?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let kl = k.trim().to_ascii_lowercase();
            let val = v.trim();
            if kl == "content-length" {
                content_length = val.parse().unwrap_or(0);
            } else if kl == "content-type" {
                content_type = val.to_string();
            }
        }
    }

    // Cap request body at 16 MB (more than enough for 4K wallpapers, prevents memory abuse)
    let clamped_len = content_length.min(16 * 1024 * 1024);
    let mut body = vec![0u8; clamped_len];
    if clamped_len > 0 {
        reader.read_exact(&mut body)?;
    }

    match (method, path) {
        ("GET", "/") => {
            send_response(
                &mut stream,
                "200 OK",
                "text/html; charset=utf-8",
                COMPANION_HTML.as_bytes(),
            )?;
        }
        ("POST", "/api/remote") => {
            if let Ok(payload) = serde_json::from_slice::<RemotePayload>(&body) {
                let cmd = match payload.key.as_str() {
                    "up" => Some(RemoteCommand::Up),
                    "down" => Some(RemoteCommand::Down),
                    "left" => Some(RemoteCommand::Left),
                    "right" => Some(RemoteCommand::Right),
                    "select" => Some(RemoteCommand::Select),
                    "back" => Some(RemoteCommand::Back),
                    "inspector" => Some(RemoteCommand::ToggleInspector),
                    _ => None,
                };
                if let Some(c) = cmd {
                    let _ = tx.send(CompanionEvent::Remote(c));
                    send_response(&mut stream, "200 OK", "application/json", br#"{"ok":true}"#)?;
                    return Ok(());
                }
            }
            send_response(
                &mut stream,
                "400 Bad Request",
                "application/json",
                br#"{"ok":false}"#,
            )?;
        }
        ("POST", "/api/wallpaper") => {
            if !body.is_empty() {
                let ext = if content_type.contains("png") {
                    "png"
                } else if content_type.contains("webp") {
                    "webp"
                } else {
                    "jpg"
                };
                let dest = upload_dir.join(format!("phone-wallpaper.{ext}"));
                if fs::write(&dest, &body).is_ok() {
                    let _ = tx.send(CompanionEvent::SetWallpaper(
                        dest.to_string_lossy().to_string(),
                    ));
                    send_response(&mut stream, "200 OK", "application/json", br#"{"ok":true}"#)?;
                    return Ok(());
                }
            }
            send_response(
                &mut stream,
                "400 Bad Request",
                "application/json",
                br#"{"ok":false}"#,
            )?;
        }
        ("POST", "/api/wallpaper-url") => {
            if let Ok(p) = serde_json::from_slice::<WallpaperUrlPayload>(&body) {
                let trimmed = p.url.trim();
                if trimmed.is_empty() {
                    let _ = tx.send(CompanionEvent::ClearWallpaper);
                } else {
                    let _ = tx.send(CompanionEvent::SetWallpaper(trimmed.to_string()));
                }
                send_response(&mut stream, "200 OK", "application/json", br#"{"ok":true}"#)?;
                return Ok(());
            }
            send_response(
                &mut stream,
                "400 Bad Request",
                "application/json",
                br#"{"ok":false}"#,
            )?;
        }
        ("POST", "/api/pair") => {
            if let Ok(p) = serde_json::from_slice::<PairPayload>(&body) {
                let _ = tx.send(CompanionEvent::PairCredentials {
                    service: p.service,
                    url: p.url,
                    token: p.token,
                });
                send_response(&mut stream, "200 OK", "application/json", br#"{"ok":true}"#)?;
                return Ok(());
            }
            send_response(
                &mut stream,
                "400 Bad Request",
                "application/json",
                br#"{"ok":false}"#,
            )?;
        }
        _ => {
            send_response(&mut stream, "404 Not Found", "text/plain", b"Not Found")?;
        }
    }

    Ok(())
}

fn send_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

const COMPANION_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1,maximum-scale=1,user-scalable=no" />
<title>OpenTV Companion</title>
<style>
  :root { color-scheme: dark; }
  * { box-sizing: border-box; font-family: -apple-system, BlinkMacSystemFont, "SF Pro Display", Inter, sans-serif; }
  body { margin: 0; background: #09090b; color: #f4f4f5; padding: 20px; max-width: 440px; margin-inline: auto; }
  h1 { font-size: 22px; margin: 0 0 4px; }
  .sub { color: #a1a1aa; font-size: 13px; margin: 0 0 20px; }
  .card { background: #18181b; border: 1px solid #27272a; border-radius: 20px; padding: 18px; margin-bottom: 16px; }
  .card h2 { font-size: 14px; text-transform: uppercase; letter-spacing: 0.08em; color: #a1a1aa; margin: 0 0 14px; }
  .dpad { display: grid; grid-template-columns: repeat(3, 1fr); gap: 10px; max-width: 240px; margin: 0 auto 14px; }
  button { background: #27272a; color: #fff; border: 1px solid #3f3f46; border-radius: 16px; padding: 16px; font-size: 16px; font-weight: 600; cursor: pointer; touch-action: manipulation; }
  button:active { transform: scale(0.96); background: #3f3f46; }
  .ok { background: #4f46e5; border-color: #6366f1; }
  .row { display: flex; gap: 10px; }
  .row button { flex: 1; padding: 12px; font-size: 14px; }
  input { width: 100%; background: #09090b; border: 1px solid #3f3f46; color: #fff; border-radius: 12px; padding: 12px; font-size: 15px; margin-bottom: 10px; }
  .status { font-size: 13px; color: #34d399; min-height: 18px; margin-top: 8px; text-align: center; }
</style>
</head>
<body>
  <h1>OpenTV Companion</h1>
  <p class="sub">Zero-typing phone remote, wallpaper &amp; account pairing</p>

  <div class="card">
    <h2>Live TV Remote</h2>
    <div class="dpad">
      <div></div>
      <button onclick="sendKey('up')">▲</button>
      <div></div>
      <button onclick="sendKey('left')">◀</button>
      <button class="ok" onclick="sendKey('select')">OK</button>
      <button onclick="sendKey('right')">▶</button>
      <div></div>
      <button onclick="sendKey('down')">▼</button>
      <div></div>
    </div>
    <div class="row">
      <button onclick="sendKey('back')">← Back</button>
      <button onclick="sendKey('inspector')">Inspector HUD</button>
    </div>
  </div>

  <div class="card">
    <h2>Live Wallpaper</h2>
    <input type="file" id="wpFile" accept="image/png,image/jpeg,image/webp" onchange="uploadWallpaper()" />
    <div class="row">
      <button onclick="clearWallpaper()">Reset to Ambient Glow</button>
    </div>
    <div class="status" id="wpStatus"></div>
  </div>

  <div class="card">
    <h2>Pair Media Server (Zero D-Pad Typing)</h2>
    <input id="svc" placeholder="Service (e.g. Jellyfin)" value="Jellyfin" />
    <input id="srvUrl" placeholder="http://192.168.1.10:8096" />
    <input id="srvToken" type="password" placeholder="API Key / Password" />
    <button class="ok" style="width:100%" onclick="pairServer()">Save to TV</button>
    <div class="status" id="pairStatus"></div>
  </div>

<script>
async function sendKey(key) {
  await fetch('/api/remote', {
    method: 'POST',
    headers: {'Content-Type': 'application/json'},
    body: JSON.stringify({ key })
  });
}
async function uploadWallpaper() {
  const f = document.getElementById('wpFile').files[0];
  if (!f) return;
  const st = document.getElementById('wpStatus');
  st.textContent = 'Uploading to TV...';
  const res = await fetch('/api/wallpaper', {
    method: 'POST',
    headers: {'Content-Type': f.type || 'image/jpeg'},
    body: await f.arrayBuffer()
  });
  st.textContent = res.ok ? 'Wallpaper updated live on TV!' : 'Upload failed';
}
async function clearWallpaper() {
  await fetch('/api/wallpaper-url', {
    method: 'POST',
    headers: {'Content-Type': 'application/json'},
    body: JSON.stringify({ url: '' })
  });
  document.getElementById('wpStatus').textContent = 'Switched back to Live Ambient Glow';
}
async function pairServer() {
  const res = await fetch('/api/pair', {
    method: 'POST',
    headers: {'Content-Type': 'application/json'},
    body: JSON.stringify({
      service: document.getElementById('svc').value,
      url: document.getElementById('srvUrl').value,
      token: document.getElementById('srvToken').value
    })
  });
  document.getElementById('pairStatus').textContent = res.ok ? 'Saved securely to TV store!' : 'Error pairing';
}
</script>
</body>
</html>
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn companion_server_starts_and_receives_remote_command() {
        let tmp = std::env::temp_dir().join("opentv-companion-test");
        let srv = CompanionServer::start(0, tmp.clone()).unwrap();
        assert!(srv.url().starts_with("http://"));

        // Send a real HTTP POST to the companion server
        let mut stream = TcpStream::connect(("127.0.0.1", srv.port())).unwrap();
        let body = r#"{"key":"select"}"#;
        let req = format!(
            "POST /api/remote HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        stream.write_all(req.as_bytes()).unwrap();
        let mut resp = String::new();
        let _ = stream.read_to_string(&mut resp);
        assert!(resp.contains("200 OK"));

        let mut received = None;
        for _ in 0..20 {
            let evs = srv.poll_events();
            if let Some(ev) = evs.into_iter().next() {
                received = Some(ev);
                break;
            }
            thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(matches!(
            received,
            Some(CompanionEvent::Remote(RemoteCommand::Select))
        ));
        let _ = fs::remove_dir_all(&tmp);
    }
}
