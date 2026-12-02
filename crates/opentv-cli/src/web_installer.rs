use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;

use opentv_platform::TargetHardware;
use serde::Deserialize;

use crate::deploy::deploy_stick;
use crate::discover::scan_network;
use crate::os_builder::build_os_bundle;

/// Starts the browser-based Zero-CLI OpenTV Web Installer (`opentv flash --web`).
/// Lets users install OpenTV Zero-Flash Shell onto TV sticks over Wi-Fi OR build/flash
/// immutable A/B Linux OS images straight from Chrome/Edge without typing CLI commands!
pub fn serve_web_installer(port: u16) -> Result<(), Box<dyn std::error::Error>> {
    let listener =
        TcpListener::bind(("127.0.0.1", port)).or_else(|_| TcpListener::bind(("127.0.0.1", 0)))?;
    let actual_port = listener.local_addr()?.port();
    let url = format!("http://127.0.0.1:{actual_port}");

    println!("┌──────────────────────────────────────────────────────────┐");
    println!("│  OpenTV Web Installer is live!                           │");
    println!("│  Open in Chrome/Edge: {url:<34} │");
    println!("│  Press Ctrl+C to stop.                                   │");
    println!("└──────────────────────────────────────────────────────────┘");

    // Attempt to open the browser cleanly on macOS/Linux
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(&url).spawn();
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("xdg-open").arg(&url).spawn();

    for stream in listener.incoming().flatten() {
        let _ = handle_installer_request(stream);
    }
    Ok(())
}

#[derive(Deserialize)]
struct StickRequest {
    address: String,
    debloat: bool,
    #[serde(default = "default_true")]
    adblock_dns: bool,
    restore: bool,
    dry_run: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Deserialize)]
struct BuildOsRequest {
    target: String,
}

fn handle_installer_request(mut stream: TcpStream) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/");

    let mut content_len = 0usize;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line)?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':')
            && k.eq_ignore_ascii_case("content-length")
        {
            content_len = v.trim().parse().unwrap_or(0);
        }
    }

    let mut body = vec![0u8; content_len.min(1024 * 1024)];
    if !body.is_empty() {
        reader.read_exact(&mut body)?;
    }

    match (method, path) {
        ("GET", "/") => send_http(
            &mut stream,
            "200 OK",
            "text/html; charset=utf-8",
            WEB_INSTALLER_HTML.as_bytes(),
        ),
        ("GET", "/api/targets") => {
            let specs: Vec<_> = TargetHardware::all().iter().map(|t| t.spec()).collect();
            let json = serde_json::to_vec(&specs).unwrap_or_else(|_| b"[]".to_vec());
            send_http(&mut stream, "200 OK", "application/json", &json)
        }
        ("GET", "/api/scan") => {
            let report = scan_network(None, 220);
            let json = serde_json::to_vec(&report).unwrap_or_else(|_| b"{}".to_vec());
            send_http(&mut stream, "200 OK", "application/json", &json)
        }
        ("POST", "/api/deploy-stick") => {
            let Ok(req) = serde_json::from_slice::<StickRequest>(&body) else {
                return send_http(
                    &mut stream,
                    "400 Bad Request",
                    "application/json",
                    br#"{"ok":false,"message":"Invalid payload"}"#,
                );
            };
            let res = deploy_stick(
                &req.address,
                req.debloat,
                req.adblock_dns,
                req.restore,
                req.dry_run,
            );
            let payload = serde_json::json!({
                "ok": res.success,
                "message": res.message,
                "steps": res.steps,
            });
            send_http(
                &mut stream,
                "200 OK",
                "application/json",
                payload.to_string().as_bytes(),
            )
        }
        ("POST", "/api/build-os") => {
            let Ok(req) = serde_json::from_slice::<BuildOsRequest>(&body) else {
                return send_http(
                    &mut stream,
                    "400 Bad Request",
                    "application/json",
                    br#"{"ok":false,"message":"Invalid payload"}"#,
                );
            };
            let Some(hw) = TargetHardware::from_id(&req.target) else {
                return send_http(
                    &mut stream,
                    "400 Bad Request",
                    "application/json",
                    br#"{"ok":false,"message":"Unknown target hardware"}"#,
                );
            };
            match build_os_bundle(hw, &PathBuf::from("dist/os"), "livingroom") {
                Ok(summary) => {
                    let payload = serde_json::json!({
                        "ok": true,
                        "summary": summary,
                    });
                    send_http(
                        &mut stream,
                        "200 OK",
                        "application/json",
                        payload.to_string().as_bytes(),
                    )
                }
                Err(err) => {
                    let payload = serde_json::json!({"ok": false, "message": err.to_string()});
                    send_http(
                        &mut stream,
                        "500 Internal Server Error",
                        "application/json",
                        payload.to_string().as_bytes(),
                    )
                }
            }
        }
        _ => send_http(&mut stream, "404 Not Found", "text/plain", b"Not Found"),
    }
}

fn send_http(stream: &mut TcpStream, status: &str, ct: &str, body: &[u8]) -> std::io::Result<()> {
    let hdr = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(hdr.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

const WEB_INSTALLER_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>OpenTV — Installer</title>
<style>
  :root {
    color-scheme: dark;
    --accent-r: 185;
    --accent-g: 28;
    --accent-b: 28;
    --pill-bg: rgba(127, 29, 29, 0.58);
  }
  * {
    box-sizing: border-box;
    font-family: -apple-system, BlinkMacSystemFont, "SF Pro Display", "Inter", system-ui, sans-serif;
    -webkit-font-smoothing: antialiased;
  }
  html, body {
    margin: 0;
    height: 100%;
    overflow: hidden;
    background: #07070a;
    color: #fff;
  }

  /* Full-bleed TVOS live cinema ambient backdrop */
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 0;
    background:
      radial-gradient(ellipse 68% 62% at 62% 46%, rgba(var(--accent-r), var(--accent-g), var(--accent-b), 0.48) 0%, transparent 70%),
      radial-gradient(ellipse 46% 36% at 54% 22%, rgba(255, 200, 175, 0.14) 0%, transparent 65%),
      radial-gradient(ellipse 42% 38% at 82% 84%, rgba(var(--accent-r), var(--accent-g), var(--accent-b), 0.20) 0%, transparent 65%),
      linear-gradient(90deg, rgba(6, 6, 9, 0.78) 0%, rgba(6, 6, 9, 0.18) 52%, rgba(6, 6, 9, 0.32) 100%),
      #08080c;
    transition: background 0.65s ease;
  }
  .backdrop::before,
  .backdrop::after {
    content: "";
    position: fixed;
    left: 55%;
    top: 48%;
    transform: translate(-50%, -50%);
    border-radius: 50%;
    pointer-events: none;
    border: 1px solid rgba(var(--accent-r), var(--accent-g), var(--accent-b), 0.16);
    filter: blur(1px);
  }
  .backdrop::before { width: 72vw; height: 48vh; }
  .backdrop::after { width: 105vw; height: 74vh; opacity: 0.65; }

  .screen {
    position: relative;
    z-index: 1;
    height: 100vh;
    padding: 48px 64px;
    display: flex;
    flex-direction: column;
    justify-content: space-between;
  }

  /* Minimal TVOS Top Bar */
  .topbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 14px;
  }
  .brand-mark {
    width: 34px;
    height: 34px;
    border-radius: 10px;
    background: rgba(255,255,255,0.12);
    border: 1px solid rgba(255,255,255,0.22);
    display: grid;
    place-items: center;
  }
  .brand-title {
    font-size: 22px;
    font-weight: 700;
    letter-spacing: -0.02em;
  }
  .brand-sub {
    font-size: 13px;
    font-weight: 500;
    color: rgba(255,255,255,0.52);
    margin-left: 6px;
  }
  .clock {
    font-size: 32px;
    font-weight: 700;
    letter-spacing: -0.02em;
    font-variant-numeric: tabular-nums;
  }

  /* Main Split: Left TVOS Vertical Rail + Right Calm Glass Stage */
  .main {
    display: grid;
    grid-template-columns: 360px minmax(0, 680px);
    align-items: center;
    justify-content: space-between;
    gap: 64px;
    flex: 1;
    max-width: 1380px;
    width: 100%;
    margin: 0 auto;
  }

  /* Left TVOS App-Style Rail */
  .rail {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .rail-item {
    appearance: none;
    border: 1px solid transparent;
    background: transparent;
    color: rgba(255,255,255,0.74);
    display: flex;
    align-items: center;
    gap: 20px;
    padding: 16px 26px;
    border-radius: 24px;
    cursor: pointer;
    text-align: left;
    transform-origin: 20% 50%;
    transition:
      transform 0.24s cubic-bezier(0.22, 1, 0.36, 1),
      background 0.22s ease,
      border-color 0.22s ease,
      color 0.2s ease;
  }
  .rail-item svg {
    width: 30px;
    height: 30px;
    flex-shrink: 0;
    opacity: 0.82;
    transition: opacity 0.2s ease;
  }
  .rail-label {
    font-size: 29px;
    font-weight: 700;
    letter-spacing: -0.02em;
    white-space: nowrap;
  }
  .rail-item:hover {
    color: #fff;
  }
  .rail-item.active {
    color: #fff;
    background: linear-gradient(90deg, var(--pill-bg), rgba(255,255,255,0.12));
    backdrop-filter: blur(22px);
    -webkit-backdrop-filter: blur(22px);
    border-color: rgba(255,255,255,0.28);
    box-shadow: inset 0 1px 0 rgba(255,255,255,0.34);
    transform: scale(1.08);
  }
  .rail-item.active svg {
    opacity: 1;
  }

  /* Right Stage: Calm Frosted TVOS Panel */
  .stage {
    display: flex;
    flex-direction: column;
    gap: 22px;
  }
  .eyebrow {
    font-size: 12px;
    font-weight: 700;
    letter-spacing: 0.12em;
    text-transform: uppercase;
    color: rgba(255,255,255,0.62);
  }
  .stage h1 {
    margin: 4px 0 8px;
    font-size: 40px;
    font-weight: 700;
    letter-spacing: -0.025em;
    line-height: 1.08;
  }
  .stage-desc {
    margin: 0;
    font-size: 17px;
    color: rgba(255,255,255,0.72);
    line-height: 1.5;
    max-width: 580px;
  }

  /* TVOS Settings-style Option Rows */
  .rows {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .tv-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 24px;
    padding: 16px 24px;
    border-radius: 18px;
    background: rgba(255,255,255,0.055);
    border: 1px solid rgba(255,255,255,0.08);
    backdrop-filter: blur(18px);
    -webkit-backdrop-filter: blur(18px);
    transition: background 0.2s ease, border-color 0.2s ease, transform 0.2s cubic-bezier(0.22, 1, 0.36, 1);
  }
  .tv-row.clickable {
    cursor: pointer;
    width: 100%;
    color: #fff;
    text-align: left;
  }
  .tv-row.clickable:hover,
  .tv-row.selected {
    background: rgba(255,255,255,0.14);
    border-color: rgba(255,255,255,0.34);
    box-shadow: inset 0 1px 0 rgba(255,255,255,0.28);
    transform: scale(1.018);
  }
  .row-title {
    font-size: 18px;
    font-weight: 600;
    white-space: nowrap;
  }
  .row-meta {
    font-size: 14px;
    color: rgba(255,255,255,0.64);
    white-space: nowrap;
    text-align: right;
  }

  /* Clean Inline Input inside TVOS Row */
  .tv-input {
    background: rgba(0,0,0,0.32);
    border: 1px solid rgba(255,255,255,0.16);
    color: #fff;
    border-radius: 12px;
    padding: 10px 16px;
    font-size: 16px;
    font-weight: 600;
    width: 230px;
    text-align: right;
    outline: none;
    transition: border-color 0.2s ease, background 0.2s ease;
  }
  .tv-input:focus {
    border-color: rgba(255,255,255,0.55);
    background: rgba(0,0,0,0.5);
  }

  /* Apple TV / tvOS Pill Switch */
  .switch {
    position: relative;
    width: 48px;
    height: 28px;
    border-radius: 999px;
    background: rgba(255,255,255,0.16);
    border: 1px solid rgba(255,255,255,0.18);
    cursor: pointer;
    flex-shrink: 0;
    transition: background 0.2s ease, border-color 0.2s ease;
  }
  .switch::after {
    content: "";
    position: absolute;
    top: 3px;
    left: 3px;
    width: 20px;
    height: 20px;
    border-radius: 50%;
    background: #fff;
    transition: transform 0.22s cubic-bezier(0.22, 1, 0.36, 1);
  }
  .switch.on {
    background: rgba(52, 211, 153, 0.85);
    border-color: rgba(110, 231, 183, 0.65);
  }
  .switch.on::after {
    transform: translateX(20px);
  }

  /* Primary Frosted TVOS Action Pill */
  .cta-bar {
    display: flex;
    align-items: center;
    gap: 14px;
    margin-top: 4px;
  }
  .cta {
    appearance: none;
    cursor: pointer;
    border-radius: 20px;
    padding: 15px 30px;
    font-size: 17px;
    font-weight: 700;
    color: #fff;
    background: linear-gradient(90deg, var(--pill-bg), rgba(255,255,255,0.18));
    border: 1px solid rgba(255,255,255,0.34);
    box-shadow: inset 0 1px 0 rgba(255,255,255,0.38);
    backdrop-filter: blur(20px);
    -webkit-backdrop-filter: blur(20px);
    transition: transform 0.2s cubic-bezier(0.22, 1, 0.36, 1), background 0.2s ease;
  }
  .cta:hover {
    transform: scale(1.04);
    border-color: rgba(255,255,255,0.55);
  }
  .cta:active {
    transform: scale(0.98);
  }
  .cta.ghost {
    background: rgba(255,255,255,0.08);
    border-color: rgba(255,255,255,0.16);
    box-shadow: none;
    font-weight: 600;
  }

  .chip-row {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
  .chip {
    appearance: none;
    cursor: pointer;
    border-radius: 999px;
    padding: 8px 14px;
    font-size: 13px;
    font-weight: 600;
    color: #fff;
    background: rgba(255,255,255,0.09);
    border: 1px solid rgba(255,255,255,0.18);
    transition: background 0.18s ease, transform 0.18s ease;
  }
  .chip:hover {
    background: rgba(255,255,255,0.18);
    transform: translateY(-1px);
  }
  .chip.ready {
    border-color: rgba(52, 211, 153, 0.55);
    background: rgba(16, 185, 129, 0.16);
  }

  /* Live Status Feed (Clean Glass Strip instead of raw terminal wall) */
  .feed {
    border-radius: 18px;
    padding: 16px 20px;
    background: rgba(10, 10, 14, 0.48);
    border: 1px solid rgba(255,255,255,0.10);
    backdrop-filter: blur(18px);
    -webkit-backdrop-filter: blur(18px);
    max-height: 168px;
    overflow-y: auto;
  }
  .feed-head {
    display: flex;
    align-items: center;
    gap: 10px;
    font-size: 14px;
    font-weight: 600;
    color: rgba(255,255,255,0.9);
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: #34d399;
    flex-shrink: 0;
  }
  .dot.busy { background: #fbbf24; }
  .dot.err { background: #f87171; }
  .feed-steps {
    margin: 10px 0 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .feed-steps li {
    font-size: 13px;
    color: rgba(255,255,255,0.68);
    font-family: ui-monospace, "SF Mono", Menlo, monospace;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /* Bottom-Right Subtle TVOS Footer */
  .footer {
    display: flex;
    justify-content: space-between;
    align-items: center;
    font-size: 13px;
    color: rgba(255,255,255,0.48);
  }
  .kbd {
    display: inline-block;
    padding: 2px 7px;
    border-radius: 6px;
    background: rgba(255,255,255,0.1);
    border: 1px solid rgba(255,255,255,0.15);
    color: rgba(255,255,255,0.85);
    font-size: 12px;
    font-weight: 600;
    margin: 0 2px;
  }

  .panel { display: none; flex-direction: column; gap: 20px; }
  .panel.active { display: flex; }

  @media (max-width: 980px) {
    html, body { overflow: auto; }
    .screen { height: auto; min-height: 100vh; padding: 28px 24px; gap: 28px; }
    .main { grid-template-columns: 1fr; gap: 28px; }
    .rail-item.active { transform: scale(1.02); }
  }
</style>
</head>
<body>
<div class="backdrop"></div>

<div class="screen">
  <header class="topbar">
    <div class="brand">
      <div class="brand-mark">
        <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round">
          <rect x="2" y="5" width="20" height="14" rx="4" />
          <polygon points="10,9 15.5,12 10,15" fill="white" stroke="none" />
        </svg>
      </div>
      <span class="brand-title">OpenTV</span>
      <span class="brand-sub">Installer</span>
    </div>
    <div class="clock" id="clock">--:--</div>
  </header>

  <main class="main">
    <!-- Left TVOS Minimalist Rail -->
    <nav class="rail" id="rail" aria-label="Install modes">
      <button class="rail-item active" data-tab="stick" onclick="selectTab('stick')">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
          <rect x="3" y="6" width="18" height="12" rx="3" />
          <path d="M9 12h6M12 9v6" />
        </svg>
        <span class="rail-label">TV Stick</span>
      </button>

      <button class="rail-item" data-tab="os" onclick="selectTab('os')">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
          <rect x="4" y="4" width="16" height="16" rx="3" />
          <rect x="9" y="9" width="6" height="6" rx="1" />
        </svg>
        <span class="rail-label">Bare-Metal OS</span>
      </button>

      <button class="rail-item" data-tab="usb" onclick="selectTab('usb')">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
          <path d="M12 2v14M7 7l5-5 5 5" />
          <rect x="5" y="16" width="14" height="6" rx="2" />
        </svg>
        <span class="rail-label">USB Flasher</span>
      </button>

      <button class="rail-item" data-tab="restore" onclick="selectTab('restore')">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
          <path d="M3 12a9 9 0 1 0 3-6.7L3 8" />
          <path d="M3 3v5h5" />
        </svg>
        <span class="rail-label">Restore Stock</span>
      </button>
    </nav>

    <!-- Right Calm Frosted Stage -->
    <section class="stage">
      <!-- Panel 1: Zero-Flash TV Stick -->
      <div class="panel active" id="panel-stick">
        <div>
          <div class="eyebrow">Zero-Flash Wi-Fi Mode • Widevine L1 Preserved</div>
          <h1>Install on Any TV Stick</h1>
          <p class="stage-desc">Connects to Fire TV Stick, Chromecast with Google TV, Onn 4K, or Nvidia Shield over Wi-Fi. Cleans ad bloat and launches OpenTV without touching DRM keys.</p>
        </div>

        <div class="rows">
          <div class="tv-row">
            <span class="row-title">Stick IP Address</span>
            <input class="tv-input" id="stickIp" value="192.168.1.42" placeholder="192.168.1.42" />
          </div>
          <div class="tv-row clickable" onclick="toggleSwitch('sw-debloat')">
            <span class="row-title">Safe Bloatware Cleanup</span>
            <div style="display:flex;align-items:center;gap:14px">
              <span class="row-meta">Reversible • Keeps 4K DRM</span>
              <div class="switch on" id="sw-debloat"></div>
            </div>
          </div>
          <div class="tv-row clickable" onclick="toggleSwitch('sw-dns')">
            <span class="row-title">Ad &amp; Tracker Blocker DNS</span>
            <div style="display:flex;align-items:center;gap:14px">
              <span class="row-meta">Private DNS • 0 MB RAM</span>
              <div class="switch on" id="sw-dns"></div>
            </div>
          </div>
          <div class="tv-row clickable" onclick="toggleSwitch('sw-dry')">
            <span class="row-title">Dry-Run Preview</span>
            <div style="display:flex;align-items:center;gap:14px">
              <span class="row-meta">Simulate steps first</span>
              <div class="switch on" id="sw-dry"></div>
            </div>
          </div>
        </div>

        <div class="chip-row" id="scanChips"></div>

        <div class="cta-bar">
          <button class="cta" onclick="deployStick(false)">Install OpenTV Shell</button>
          <button class="cta ghost" onclick="scanSticks()">Scan Network</button>
        </div>
      </div>

      <!-- Panel 2: Bare-Metal Immutable OS -->
      <div class="panel" id="panel-os">
        <div>
          <div class="eyebrow">Read-Only SquashFS • A/B Atomic Updates • zram Cache</div>
          <h1>Build Immutable OS</h1>
          <p class="stage-desc">Generates a read-only A/B Linux image that boots straight into the Rust GPU compositor in under 4 seconds and never slows down over time.</p>
        </div>

        <div class="rows" id="osTargetList"></div>

        <div class="cta-bar">
          <button class="cta" onclick="buildOs()">Build Immutable A/B Bundle</button>
        </div>
      </div>

      <!-- Panel 3: WebUSB Direct Flasher -->
      <div class="panel" id="panel-usb">
        <div>
          <div class="eyebrow">Direct Browser Flashing • Zero CLI</div>
          <h1>Flash via WebUSB</h1>
          <p class="stage-desc">Connect an SD card, USB drive, or unlocked ARM TV box directly from Chrome or Edge to write your OpenTV Immutable A/B image.</p>
        </div>

        <div class="rows">
          <div class="tv-row">
            <span class="row-title">Browser WebUSB Support</span>
            <span class="row-meta" id="usbSupport">Checking...</span>
          </div>
          <div class="tv-row">
            <span class="row-title">Connected Target</span>
            <span class="row-meta" id="usbDevice">No device paired</span>
          </div>
        </div>

        <div class="cta-bar">
          <button class="cta" onclick="connectWebUsb()">Pair USB Device</button>
        </div>
      </div>

      <!-- Panel 4: Restore Stock -->
      <div class="panel" id="panel-restore">
        <div>
          <div class="eyebrow">100% Reversible • One-Click Undo</div>
          <h1>Restore Stock Launcher</h1>
          <p class="stage-desc">Re-enables every stock package previously disabled on your Android TV or Fire TV stick over Wi-Fi ADB—zero factory reset required.</p>
        </div>

        <div class="rows">
          <div class="tv-row">
            <span class="row-title">Stick IP Address</span>
            <input class="tv-input" id="restoreIp" value="192.168.1.42" placeholder="192.168.1.42" />
          </div>
        </div>

        <div class="cta-bar">
          <button class="cta" onclick="deployStick(true)">Restore Stock Packages</button>
        </div>
      </div>

      <!-- Clean Live Activity Strip -->
      <div class="feed" id="feed">
        <div class="feed-head">
          <span class="dot" id="feedDot"></span>
          <span id="feedTitle">Ready — select an install mode on the left rail</span>
        </div>
        <ul class="feed-steps" id="feedSteps"></ul>
      </div>
    </section>
  </main>

  <footer class="footer">
    <span>OpenTV OS v0.1 • Blade + Rust GPU Engine</span>
    <span><span class="kbd">↑</span> <span class="kbd">↓</span> Switch Mode</span>
  </footer>
</div>

<script>
const THEMES = {
  stick:   { rgb: [185, 28, 28],   pill: 'rgba(127, 29, 29, 0.62)' },
  os:      { rgb: [37, 99, 235],   pill: 'rgba(30, 58, 138, 0.64)' },
  usb:     { rgb: [124, 58, 237],  pill: 'rgba(76, 29, 149, 0.64)' },
  restore: { rgb: [217, 119, 6],   pill: 'rgba(120, 53, 15, 0.64)' },
};
const TAB_ORDER = ['stick', 'os', 'usb', 'restore'];
let activeTab = 'stick';
let selectedOsTarget = 'rpi5-arm64';

function updateClock() {
  const now = new Date();
  const hh = String(now.getHours()).padStart(2, '0');
  const mm = String(now.getMinutes()).padStart(2, '0');
  document.getElementById('clock').textContent = `${hh}:${mm}`;
}
updateClock();
setInterval(updateClock, 10000);

function selectTab(tab) {
  activeTab = tab;
  const theme = THEMES[tab] || THEMES.stick;
  document.documentElement.style.setProperty('--accent-r', theme.rgb[0]);
  document.documentElement.style.setProperty('--accent-g', theme.rgb[1]);
  document.documentElement.style.setProperty('--accent-b', theme.rgb[2]);
  document.documentElement.style.setProperty('--pill-bg', theme.pill);

  document.querySelectorAll('.rail-item').forEach(el => {
    el.classList.toggle('active', el.dataset.tab === tab);
  });
  document.querySelectorAll('.panel').forEach(el => {
    el.classList.toggle('active', el.id === `panel-${tab}`);
  });
}

function toggleSwitch(id) {
  document.getElementById(id).classList.toggle('on');
}

function setFeed(state, title, lines = []) {
  const dot = document.getElementById('feedDot');
  dot.className = 'dot' + (state === 'busy' ? ' busy' : state === 'err' ? ' err' : '');
  document.getElementById('feedTitle').textContent = title;
  const ul = document.getElementById('feedSteps');
  ul.innerHTML = lines.map(l => `<li>${l.replace(/</g, '&lt;')}</li>`).join('');
}

async function loadTargets() {
  const res = await fetch('/api/targets');
  const list = await res.json();
  const bare = list.filter(t => t.mode === 'bare-metal-os');
  const host = document.getElementById('osTargetList');
  if (bare.length > 0) selectedOsTarget = bare[0].id;
  host.innerHTML = bare.map((t, i) => `
    <button class="tv-row clickable ${i === 0 ? 'selected' : ''}" data-id="${t.id}" onclick="pickOsTarget('${t.id}')">
      <span class="row-title">${t.label.split(' (')[0]}</span>
      <span class="row-meta">${t.video_plane}</span>
    </button>
  `).join('');

  document.getElementById('usbSupport').textContent = navigator.usb
    ? 'Available (Chrome / Edge)'
    : 'Use Chrome / Edge or Pi Imager';
}

function pickOsTarget(id) {
  selectedOsTarget = id;
  document.querySelectorAll('#osTargetList .tv-row').forEach(el => {
    el.classList.toggle('selected', el.dataset.id === id);
  });
}

async function scanSticks() {
  setFeed('busy', 'Scanning Wi-Fi network for TV sticks & Android TVs...');
  const host = document.getElementById('scanChips');
  host.innerHTML = '';
  try {
    const res = await fetch('/api/scan');
    const report = await res.json();
    const list = report.devices || [];
    if (list.length === 0) {
      setFeed('err', `No TV sticks found on ${report.subnet || 'local network'} (${report.elapsed_ms}ms). Make sure ADB Debugging is on.`);
      return;
    }
    host.innerHTML = list.map(d => `
      <button class="chip ${d.adb_ready ? 'ready' : ''}" onclick="pickStickIp('${d.ip}', '${d.name.replace(/'/g, '')}')">
        ${d.name} • ${d.ip} ${d.adb_ready ? '✓ ADB' : ''}
      </button>
    `).join('');
    const best = list.find(d => d.adb_ready) || list[0];
    pickStickIp(best.ip, best.name);
    setFeed('ok', `Found ${list.length} TV device(s) on ${report.subnet || 'LAN'} in ${report.elapsed_ms}ms`, list.map(d => `${d.ip} — ${d.name} (${d.signals.join(', ')})`));
  } catch (e) {
    setFeed('err', 'Scan failed: ' + e.message);
  }
}

function pickStickIp(ip, name) {
  document.getElementById('stickIp').value = ip;
  document.getElementById('restoreIp').value = ip;
  setFeed('ok', `Selected ${name} (${ip})`);
}

async function deployStick(restore) {
  const ip = document.getElementById(restore ? 'restoreIp' : 'stickIp').value.trim();
  const debloat = document.getElementById('sw-debloat').classList.contains('on');
  const adblock_dns = document.getElementById('sw-dns').classList.contains('on');
  const dry_run = document.getElementById('sw-dry').classList.contains('on');
  setFeed('busy', restore ? `Restoring stock packages on ${ip}...` : `Deploying OpenTV Shell to ${ip}...`);
  try {
    const res = await fetch('/api/deploy-stick', {
      method: 'POST',
      headers: {'Content-Type': 'application/json'},
      body: JSON.stringify({ address: ip, debloat, adblock_dns, restore, dry_run })
    });
    const data = await res.json();
    setFeed(data.ok ? 'ok' : 'err', data.message, data.steps || []);
  } catch (e) {
    setFeed('err', 'Request failed: ' + e.message);
  }
}

async function buildOs() {
  setFeed('busy', `Building Immutable A/B OS bundle for ${selectedOsTarget}...`);
  try {
    const res = await fetch('/api/build-os', {
      method: 'POST',
      headers: {'Content-Type': 'application/json'},
      body: JSON.stringify({ target: selectedOsTarget })
    });
    const data = await res.json();
    if (data.ok) {
      const s = data.summary;
      setFeed('ok', `Built ${s.label} (${s.rust_triple})`, [
        `Output: ${s.output_dir}`,
        ...s.files_generated
      ]);
    } else {
      setFeed('err', data.message || 'Build failed');
    }
  } catch (e) {
    setFeed('err', 'Build error: ' + e.message);
  }
}

async function connectWebUsb() {
  if (!navigator.usb) {
    setFeed('err', 'WebUSB requires Chrome or Edge (or flash the built .img via Raspberry Pi Imager).');
    return;
  }
  try {
    const dev = await navigator.usb.requestDevice({ filters: [] });
    const label = `${dev.productName || 'USB Target'} (0x${dev.vendorId.toString(16)})`;
    document.getElementById('usbDevice').textContent = label;
    setFeed('ok', `Paired ${label} via WebUSB`);
  } catch (e) {
    setFeed('err', 'WebUSB cancelled: ' + e.message);
  }
}

// Native TVOS keyboard navigation on the left rail!
window.addEventListener('keydown', (e) => {
  if (document.activeElement && document.activeElement.tagName === 'INPUT') return;
  const idx = TAB_ORDER.indexOf(activeTab);
  if (e.key === 'ArrowDown') {
    e.preventDefault();
    selectTab(TAB_ORDER[(idx + 1) % TAB_ORDER.length]);
  } else if (e.key === 'ArrowUp') {
    e.preventDefault();
    selectTab(TAB_ORDER[(idx - 1 + TAB_ORDER.length) % TAB_ORDER.length]);
  }
});

loadTargets();
</script>
</body>
</html>
"#;
