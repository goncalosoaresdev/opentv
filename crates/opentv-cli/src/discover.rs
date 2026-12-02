use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream, UdpSocket};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;

/// A TV stick, Android TV, Chromecast, Fire TV, or OpenTV node discovered on the local network.
#[derive(Debug, Clone, Serialize)]
pub struct DiscoveredDevice {
    /// IPv4 address (or USB serial if attached over USB ADB).
    pub ip: String,
    /// Human-friendly name or hardware model (e.g. "MiTV-AESP0", "Living Room TV").
    pub name: String,
    /// Detected device category (e.g. "OpenTV Stick", "Android TV / Stick", "Smart TV").
    pub kind: String,
    /// Whether TCP port 5555 (ADB over Wi-Fi) is open and ready for `opentv deploy --stick`.
    pub adb_ready: bool,
    /// Whether OpenTV Companion (port 8787) is currently running on this device.
    pub opentv_active: bool,
    /// Whether Google Cast / DIAL (port 8008) was detected.
    pub cast_ready: bool,
    /// Extra discovery hints (e.g. "ADB Connected", "Port 5555", "SSDP", "Cast 8008").
    pub signals: Vec<String>,
    /// Helpful next action for the user.
    pub hint: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScanReport {
    pub local_ip: Option<String>,
    pub subnet: Option<String>,
    pub elapsed_ms: u64,
    pub devices: Vec<DiscoveredDevice>,
}

#[derive(Default)]
struct RawEntry {
    name: Option<String>,
    model: Option<String>,
    adb_ready: bool,
    adb_connected: bool,
    opentv_active: bool,
    cast_ready: bool,
    ssdp_server: Option<String>,
    signals: Vec<String>,
}

impl RawEntry {
    fn add_signal(&mut self, sig: &str) {
        if !self.signals.iter().any(|s| s == sig) {
            self.signals.push(sig.to_string());
        }
    }
}

/// Scans the local network for TV sticks, Android TVs, Fire TVs, Smart TVs, and active OpenTV devices.
///
/// Combines 3 fast parallel probes (~1 second total):
/// 1. Active `adb devices -l` sessions
/// 2. SSDP multicast discovery (`239.255.255.250:1900` DIAL / Smart TVs)
/// 3. Parallel `/24` TCP sweep on ports `5555` (ADB), `8008` (Cast/Android TV), and `8787` (OpenTV)
pub fn scan_network(subnet_override: Option<&str>, timeout_ms: u64) -> ScanReport {
    let start = Instant::now();
    let local_ip = detect_local_ipv4();
    let subnet_prefix = subnet_override.map(normalize_subnet_prefix).or_else(|| {
        local_ip.map(|ip| {
            let o = ip.octets();
            format!("{}.{}.{}", o[0], o[1], o[2])
        })
    });

    let found: Arc<Mutex<BTreeMap<String, RawEntry>>> = Arc::new(Mutex::new(BTreeMap::new()));

    // Thread 1: Query existing `adb devices -l` (instant)
    let found_adb = Arc::clone(&found);
    let adb_handle = thread::spawn(move || {
        probe_adb_devices(&found_adb);
    });

    // Thread 2: SSDP multicast discovery for Smart TVs / Fire TV / Cast / DIAL
    let found_ssdp = Arc::clone(&found);
    let ssdp_handle = thread::spawn(move || {
        probe_ssdp(&found_ssdp, Duration::from_millis(650));
    });

    // Thread 3: Parallel /24 TCP scan on 5555 (ADB), 8008 (Cast/Android TV), 8787 (OpenTV)
    if let Some(ref prefix) = subnet_prefix {
        let local_str = local_ip.map(|ip| ip.to_string());
        scan_subnet_ports(
            prefix,
            local_str.as_deref(),
            Duration::from_millis(timeout_ms.clamp(80, 1000)),
            &found,
        );
    }

    let _ = adb_handle.join();
    let _ = ssdp_handle.join();

    // Enrich discovered IPs with friendly names from Cast/DIAL HTTP XML when needed
    let ips_to_enrich: Vec<(String, bool, bool)> = {
        let map = found.lock().unwrap();
        map.iter()
            .filter(|(_, e)| e.name.is_none() && (e.cast_ready || e.opentv_active))
            .map(|(ip, e)| (ip.clone(), e.cast_ready, e.opentv_active))
            .collect()
    };

    let mut enrich_handles = Vec::new();
    for (ip, has_cast, has_opentv) in ips_to_enrich {
        let found_ref = Arc::clone(&found);
        enrich_handles.push(thread::spawn(move || {
            if has_cast && let Some(friendly) = fetch_cast_friendly_name(&ip) {
                let mut map = found_ref.lock().unwrap();
                if let Some(entry) = map.get_mut(&ip)
                    && entry.name.is_none()
                {
                    entry.name = Some(friendly);
                }
                return;
            }
            if has_opentv {
                let mut map = found_ref.lock().unwrap();
                if let Some(entry) = map.get_mut(&ip)
                    && entry.name.is_none()
                {
                    entry.name = Some("OpenTV Device".into());
                }
            }
        }));
    }
    for h in enrich_handles {
        let _ = h.join();
    }

    // Build final sorted list
    let map = found.lock().unwrap();
    let mut devices: Vec<DiscoveredDevice> = map
        .iter()
        .map(|(ip, e)| {
            let name = e
                .name
                .clone()
                .or_else(|| e.model.clone())
                .or_else(|| e.ssdp_server.clone())
                .unwrap_or_else(|| {
                    if e.adb_ready {
                        "Android TV / Fire TV Stick".into()
                    } else if e.cast_ready {
                        "Android TV / Chromecast".into()
                    } else if e.opentv_active {
                        "OpenTV Shell".into()
                    } else {
                        "Smart TV".into()
                    }
                });

            let kind = if e.opentv_active {
                "OpenTV Stick"
            } else if e.adb_ready && e.cast_ready {
                "Android TV / Stick"
            } else if e.adb_ready {
                "TV Stick (ADB)"
            } else if e.cast_ready {
                "Android TV / Cast"
            } else {
                "Smart TV (SSDP)"
            }
            .to_string();

            let hint = if e.adb_ready {
                format!("opentv deploy --stick {ip}")
            } else if e.opentv_active {
                format!("OpenTV running (http://{ip}:8787)")
            } else {
                "Enable USB/Network Debugging in TV Developer Options to deploy".into()
            };

            DiscoveredDevice {
                ip: ip.clone(),
                name,
                kind,
                adb_ready: e.adb_ready,
                opentv_active: e.opentv_active,
                cast_ready: e.cast_ready,
                signals: e.signals.clone(),
                hint,
            }
        })
        .collect();

    // Sort priority: OpenTV active > ADB ready > Cast ready > Smart TV, then IPv4 order
    devices.sort_by(|a, b| {
        let rank = |d: &DiscoveredDevice| -> u8 {
            if d.opentv_active && d.adb_ready {
                0
            } else if d.adb_ready {
                1
            } else if d.opentv_active {
                2
            } else if d.cast_ready {
                3
            } else {
                4
            }
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| ipv4_sort_key(&a.ip).cmp(&ipv4_sort_key(&b.ip)))
    });

    ScanReport {
        local_ip: local_ip.map(|ip| ip.to_string()),
        subnet: subnet_prefix.map(|p| format!("{p}.0/24")),
        elapsed_ms: start.elapsed().as_millis() as u64,
        devices,
    }
}

fn ipv4_sort_key(ip: &str) -> (u8, [u8; 4], String) {
    if let Ok(parsed) = ip.parse::<Ipv4Addr>() {
        (0, parsed.octets(), String::new())
    } else {
        (1, [255; 4], ip.to_string())
    }
}

fn normalize_subnet_prefix(input: &str) -> String {
    let trimmed = input.trim().trim_end_matches("/24").trim_end_matches('.');
    let parts: Vec<&str> = trimmed.split('.').collect();
    if parts.len() >= 3 {
        format!("{}.{}.{}", parts[0], parts[1], parts[2])
    } else {
        trimmed.to_string()
    }
}

/// Detects the machine's active LAN IPv4 address using a non-transmitting UDP route probe.
pub fn detect_local_ipv4() -> Option<Ipv4Addr> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    match sock.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(v4) if !v4.is_loopback() => Some(v4),
        _ => None,
    }
}

/// Scans `.1..=254` on the `/24` subnet across TV ports (`5555`, `8008`, `8787`) using a fast thread pool.
fn scan_subnet_ports(
    prefix: &str,
    local_ip: Option<&str>,
    timeout: Duration,
    found: &Arc<Mutex<BTreeMap<String, RawEntry>>>,
) {
    let octets: Vec<u8> = prefix
        .split('.')
        .filter_map(|p| p.parse::<u8>().ok())
        .collect();
    if octets.len() != 3 {
        return;
    }

    let mut jobs: Vec<(Ipv4Addr, u16)> = Vec::with_capacity(254 * 3);
    for host in 1u8..=254u8 {
        let ip = Ipv4Addr::new(octets[0], octets[1], octets[2], host);
        if local_ip.is_some_and(|loc| ip.to_string() == loc) {
            continue;
        }
        jobs.push((ip, 5555));
        jobs.push((ip, 8008));
        jobs.push((ip, 8787));
    }

    // 192 worker threads across (ip, port) pairs → ~4 sequential timeouts (~0.9s wall-clock)
    let worker_count = 192usize;
    let queue = Arc::new(Mutex::new(jobs.into_iter()));
    let mut handles = Vec::with_capacity(worker_count);

    for _ in 0..worker_count {
        let q = Arc::clone(&queue);
        let found_ref = Arc::clone(found);
        handles.push(thread::spawn(move || {
            loop {
                let next_job = {
                    let mut guard = q.lock().unwrap();
                    guard.next()
                };
                let Some((ip, port)) = next_job else { break };

                if tcp_port_open(ip, port, timeout) {
                    let mut map = found_ref.lock().unwrap();
                    let entry = map.entry(ip.to_string()).or_default();
                    match port {
                        5555 => {
                            entry.adb_ready = true;
                            entry.add_signal("ADB :5555");
                        }
                        8008 => {
                            entry.cast_ready = true;
                            entry.add_signal("Cast :8008");
                        }
                        8787 => {
                            entry.opentv_active = true;
                            entry.add_signal("OpenTV :8787");
                        }
                        _ => {}
                    }
                }
            }
        }));
    }

    for h in handles {
        let _ = h.join();
    }
}

fn tcp_port_open(ip: Ipv4Addr, port: u16, timeout: Duration) -> bool {
    let addr = SocketAddr::V4(SocketAddrV4::new(ip, port));
    TcpStream::connect_timeout(&addr, timeout).is_ok()
}

/// Parses `adb devices -l` to instantly include already-connected Wi-Fi or USB TV sticks.
fn probe_adb_devices(found: &Arc<Mutex<BTreeMap<String, RawEntry>>>) {
    let Some(adb) = find_adb_binary() else {
        return;
    };
    let Ok(out) = Command::new(adb).args(["devices", "-l"]).output() else {
        return;
    };
    if !out.status.success() {
        return;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    for parsed in parse_adb_devices_output(&stdout) {
        let mut map = found.lock().unwrap();
        let entry = map.entry(parsed.ip).or_default();
        entry.adb_ready = true;
        entry.adb_connected = parsed.state == "device";
        if let Some(model) = parsed.model {
            entry.model = Some(model.clone());
            if entry.name.is_none() {
                entry.name = Some(model);
            }
        }
        if parsed.state == "device" {
            entry.add_signal("ADB Connected");
        } else {
            entry.add_signal(&format!("ADB ({})", parsed.state));
        }
    }
}

#[derive(Debug, PartialEq)]
struct ParsedAdbLine {
    ip: String,
    state: String,
    model: Option<String>,
}

fn parse_adb_devices_output(stdout: &str) -> Vec<ParsedAdbLine> {
    let mut results = Vec::new();
    for line in stdout.lines().skip(1) {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('*') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(serial) = parts.next() else { continue };
        let Some(state) = parts.next() else { continue };
        if state == "offline" {
            continue;
        }
        // Strip `:5555` from IPv4 Wi-Fi serials so we deduplicate with the TCP scan
        let ip = serial.strip_suffix(":5555").unwrap_or(serial).to_string();

        let mut model = None;
        for token in parts {
            if let Some(m) = token.strip_prefix("model:") {
                model = Some(m.replace('_', "-"));
            }
        }

        results.push(ParsedAdbLine {
            ip,
            state: state.to_string(),
            model,
        });
    }
    results
}

fn find_adb_binary() -> Option<String> {
    let candidates = [
        "adb",
        "/opt/homebrew/bin/adb",
        "/usr/local/bin/adb",
        "/opt/homebrew/share/android-commandlinetools/platform-tools/adb",
    ];
    for bin in candidates {
        if Command::new(bin)
            .arg("version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
        {
            return Some(bin.to_string());
        }
    }
    None
}

/// Sends SSDP M-SEARCH multicast probes (`239.255.255.250:1900`) to find Android TVs, Fire TVs,
/// Chromecasts, LG/Samsung/Sony Smart TVs, and DIAL receivers.
fn probe_ssdp(found: &Arc<Mutex<BTreeMap<String, RawEntry>>>, wait: Duration) {
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else {
        return;
    };
    let _ = sock.set_read_timeout(Some(Duration::from_millis(120)));

    let multicast = SocketAddrV4::new(Ipv4Addr::new(239, 255, 255, 250), 1900);
    let probes = [
        "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\nST: urn:dial-multiscreen-org:service:dial:1\r\n\r\n",
        "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\nST: urn:schemas-upnp-org:device:MediaRenderer:1\r\n\r\n",
    ];

    for msg in probes {
        let _ = sock.send_to(msg.as_bytes(), multicast);
    }

    let deadline = Instant::now() + wait;
    let mut buf = [0u8; 2048];
    let mut locations: BTreeMap<String, String> = BTreeMap::new();

    while Instant::now() < deadline {
        match sock.recv_from(&mut buf) {
            Ok((len, SocketAddr::V4(src))) => {
                let text = String::from_utf8_lossy(&buf[..len]);
                let ip = src.ip().to_string();
                let mut server = None;
                let mut location = None;
                for line in text.lines() {
                    if let Some((k, v)) = line.split_once(':') {
                        if k.eq_ignore_ascii_case("server") {
                            server = Some(v.trim().to_string());
                        } else if k.eq_ignore_ascii_case("location") {
                            location = Some(v.trim().to_string());
                        }
                    }
                }
                let mut map = found.lock().unwrap();
                let entry = map.entry(ip.clone()).or_default();
                entry.add_signal("SSDP/DIAL");
                if let Some(s) = server
                    && entry.ssdp_server.is_none()
                {
                    entry.ssdp_server = Some(clean_ssdp_server(&s));
                }
                if let Some(loc) = location {
                    locations.entry(ip).or_insert(loc);
                }
            }
            _ => continue,
        }
    }

    // Fetch `<friendlyName>` from SSDP LOCATION XML if fast & local
    for (ip, loc) in locations {
        if let Some(friendly) = fetch_http_xml_friendly_name(&loc) {
            let mut map = found.lock().unwrap();
            if let Some(entry) = map.get_mut(&ip) {
                entry.name = Some(friendly);
            }
        }
    }
}

fn clean_ssdp_server(raw: &str) -> String {
    let short = raw.split_whitespace().take(3).collect::<Vec<_>>().join(" ");
    if short.len() > 36 {
        format!("{}…", &short[..35])
    } else {
        short
    }
}

/// Queries Android TV / Chromecast `/ssdp/device-desc.xml` on port 8008 for `<friendlyName>` or `<modelName>`.
fn fetch_cast_friendly_name(ip: &str) -> Option<String> {
    let url = format!("http://{ip}:8008/ssdp/device-desc.xml");
    if let Some(name) = fetch_http_xml_friendly_name(&url) {
        return Some(name);
    }
    // Fallback to `/setup/eureka_info` JSON (`"name":"..."`)
    let body = http_get_local(ip, 8008, "/setup/eureka_info", Duration::from_millis(320))?;
    extract_json_string_field(&body, "name")
}

fn fetch_http_xml_friendly_name(url: &str) -> Option<String> {
    let rest = url.strip_prefix("http://")?;
    let (host_port, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().ok()?),
        None => (host_port, 80),
    };
    let body = http_get_local(host, port, path, Duration::from_millis(350))?;
    extract_xml_tag(&body, "friendlyName").or_else(|| extract_xml_tag(&body, "modelName"))
}

fn http_get_local(host: &str, port: u16, path: &str, timeout: Duration) -> Option<String> {
    let ip: Ipv4Addr = host.parse().ok()?;
    let addr = SocketAddr::V4(SocketAddrV4::new(ip, port));
    let mut stream = TcpStream::connect_timeout(&addr, timeout).ok()?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let req = format!("GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).ok()?;

    let mut raw = Vec::with_capacity(4096);
    let mut buf = [0u8; 1024];
    while raw.len() < 16384 {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => raw.extend_from_slice(&buf[..n]),
            Err(_) => break,
        }
    }
    let text = String::from_utf8_lossy(&raw);
    let body = text.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or(&text);
    Some(body.to_string())
}

fn extract_xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)?;
    let val = xml[start..start + end].trim();
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}

fn extract_json_string_field(json: &str, field: &str) -> Option<String> {
    let needle = format!("\"{field}\":\"");
    let start = json.find(&needle)? + needle.len();
    let end = json[start..].find('"')?;
    let val = json[start..start + end].trim();
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_adb_devices_and_extracts_model() {
        let sample = "\
List of devices attached
192.168.1.42:5555      device product:aquaman model:MiTV_AESP0 device:aquaman transport_id:1
192.168.1.99:5555      unauthorized transport_id:2
emulator-5554          offline
";
        let parsed = parse_adb_devices_output(sample);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].ip, "192.168.1.42");
        assert_eq!(parsed[0].state, "device");
        assert_eq!(parsed[0].model.as_deref(), Some("MiTV-AESP0"));
        assert_eq!(parsed[1].ip, "192.168.1.99");
        assert_eq!(parsed[1].state, "unauthorized");
    }

    #[test]
    fn extracts_cast_xml_friendly_name() {
        let xml = "<device><friendlyName>Living Room Mi Stick</friendlyName><modelName>MiTV-AESP0</modelName></device>";
        assert_eq!(
            extract_xml_tag(xml, "friendlyName").as_deref(),
            Some("Living Room Mi Stick")
        );
    }
}
