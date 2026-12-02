package org.opentv.shell;

import java.io.BufferedReader;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.Inet4Address;
import java.net.InetAddress;
import java.net.NetworkInterface;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.util.Enumeration;

/**
 * Tiny zero-dependency LAN Companion HTTP server running right on the TV stick (port 8787).
 * Allows uploading custom wallpapers & sending remote commands from any phone on the same Wi-Fi.
 */
public final class CompanionServer {
    public interface Listener {
        void onRemoteKey(String key);
        void onWallpaperUpdated(File file);
        void onWallpaperCleared();
    }

    private final File wallpaperFile;
    private final Listener listener;
    private volatile boolean running = true;
    private ServerSocket serverSocket;
    private int boundPort = 8787;

    public CompanionServer(File filesDir, Listener listener) {
        this.wallpaperFile = new File(filesDir, "custom_wallpaper.img");
        this.listener = listener;
    }

    public File getWallpaperFile() {
        return wallpaperFile;
    }

    public String getUrl() {
        return "http://" + detectLanIp() + ":" + boundPort;
    }

    public void start() {
        Thread t = new Thread(() -> {
            try {
                try {
                    serverSocket = new ServerSocket(8787);
                } catch (Exception e) {
                    serverSocket = new ServerSocket(0);
                }
                boundPort = serverSocket.getLocalPort();
                while (running) {
                    final Socket sock = serverSocket.accept();
                    new Thread(() -> handleClient(sock), "opentv-http").start();
                }
            } catch (Exception ignored) {
            }
        }, "opentv-companion");
        t.setDaemon(true);
        t.start();
    }

    public void stop() {
        running = false;
        try {
            if (serverSocket != null) serverSocket.close();
        } catch (Exception ignored) {
        }
    }

    private void handleClient(Socket sock) {
        try {
            sock.setSoTimeout(5000);
            InputStream in = sock.getInputStream();
            OutputStream out = sock.getOutputStream();

            // Read HTTP headers byte-by-byte until \r\n\r\n
            ByteArrayOutputStream hdrBuf = new ByteArrayOutputStream();
            int prev = -1, cur, state = 0;
            while ((cur = in.read()) != -1) {
                hdrBuf.write(cur);
                if (state == 0 && cur == '\r') state = 1;
                else if (state == 1 && cur == '\n') state = 2;
                else if (state == 2 && cur == '\r') state = 3;
                else if (state == 3 && cur == '\n') break;
                else state = (cur == '\r') ? 1 : 0;
                if (hdrBuf.size() > 16384) break;
                prev = cur;
            }
            if (prev == -1 && hdrBuf.size() == 0) return;

            String headerStr = hdrBuf.toString("UTF-8");
            String[] lines = headerStr.split("\r\n");
            if (lines.length == 0) return;
            String[] reqParts = lines[0].split(" ");
            String method = reqParts.length > 0 ? reqParts[0] : "";
            String path = reqParts.length > 1 ? reqParts[1] : "/";

            int contentLen = 0;
            for (int i = 1; i < lines.length; i++) {
                int colon = lines[i].indexOf(':');
                if (colon > 0) {
                    String k = lines[i].substring(0, colon).trim().toLowerCase();
                    String v = lines[i].substring(colon + 1).trim();
                    if ("content-length".equals(k)) {
                        try {
                            contentLen = Integer.parseInt(v);
                        } catch (Exception ignored) {
                        }
                    }
                }
            }

            int capped = Math.min(Math.max(contentLen, 0), 12 * 1024 * 1024);
            byte[] body = new byte[capped];
            int read = 0;
            while (read < capped) {
                int n = in.read(body, read, capped - read);
                if (n <= 0) break;
                read += n;
            }

            if ("GET".equals(method) && "/".equals(path)) {
                send(out, "200 OK", "text/html; charset=utf-8", HTML.getBytes(StandardCharsets.UTF_8));
            } else if ("POST".equals(method) && "/api/remote".equals(path)) {
                String key = new String(body, 0, read, StandardCharsets.UTF_8).trim();
                listener.onRemoteKey(key);
                send(out, "200 OK", "application/json", "{\"ok\":true}".getBytes(StandardCharsets.UTF_8));
            } else if ("POST".equals(method) && "/api/wallpaper".equals(path) && read > 0) {
                File tmp = new File(wallpaperFile.getParentFile(), "custom_wallpaper.tmp");
                try (FileOutputStream fos = new FileOutputStream(tmp)) {
                    fos.write(body, 0, read);
                }
                if (tmp.renameTo(wallpaperFile)) {
                    listener.onWallpaperUpdated(wallpaperFile);
                }
                send(out, "200 OK", "application/json", "{\"ok\":true}".getBytes(StandardCharsets.UTF_8));
            } else if ("POST".equals(method) && "/api/wallpaper-clear".equals(path)) {
                if (wallpaperFile.exists()) wallpaperFile.delete();
                listener.onWallpaperCleared();
                send(out, "200 OK", "application/json", "{\"ok\":true}".getBytes(StandardCharsets.UTF_8));
            } else {
                send(out, "404 Not Found", "text/plain", "Not Found".getBytes(StandardCharsets.UTF_8));
            }
        } catch (Exception ignored) {
        } finally {
            try { sock.close(); } catch (Exception ignored) {}
        }
    }

    private static void send(OutputStream out, String status, String ct, byte[] body) throws Exception {
        String hdr = "HTTP/1.1 " + status + "\r\nContent-Type: " + ct
                + "\r\nContent-Length: " + body.length + "\r\nConnection: close\r\n\r\n";
        out.write(hdr.getBytes(StandardCharsets.UTF_8));
        out.write(body);
        out.flush();
    }

    public static String detectLanIp() {
        try {
            Enumeration<NetworkInterface> ifaces = NetworkInterface.getNetworkInterfaces();
            while (ifaces.hasMoreElements()) {
                NetworkInterface iface = ifaces.nextElement();
                if (!iface.isUp() || iface.isLoopback()) continue;
                Enumeration<InetAddress> addrs = iface.getInetAddresses();
                while (addrs.hasMoreElements()) {
                    InetAddress addr = addrs.nextElement();
                    if (addr instanceof Inet4Address && !addr.isLoopbackAddress()) {
                        return addr.getHostAddress();
                    }
                }
            }
        } catch (Exception ignored) {
        }
        return "127.0.0.1";
    }

    private static final String HTML =
            "<!doctype html><html><head><meta charset='utf-8'/><meta name='viewport' content='width=device-width,initial-scale=1'/>"
            + "<title>OpenTV Companion</title><style>"
            + "*{box-sizing:border-box;font-family:-apple-system,BlinkMacSystemFont,sans-serif}"
            + "body{margin:0;background:#08080c;color:#fff;padding:24px;max-width:420px;margin-inline:auto}"
            + ".card{background:rgba(255,255,255,0.06);border:1px solid rgba(255,255,255,0.12);border-radius:22px;padding:20px;margin-bottom:16px}"
            + "h1{margin:0 0 4px;font-size:24px}p{margin:0 0 18px;color:#a1a1aa;font-size:13px}"
            + ".dpad{display:grid;grid-template-columns:repeat(3,1fr);gap:10px;max-width:240px;margin:0 auto 14px}"
            + "button{background:rgba(255,255,255,0.1);color:#fff;border:1px solid rgba(255,255,255,0.18);border-radius:16px;padding:15px;font-size:16px;font-weight:700}"
            + ".ok{background:rgba(153,27,27,0.75);border-color:rgba(255,255,255,0.35)}"
            + ".row{display:flex;gap:10px}.row button{flex:1;font-size:14px;padding:12px}"
            + "input[type=file]{width:100%;margin-bottom:12px;color:#d4d4d8}"
            + "#st{font-size:13px;color:#34d399;margin-top:8px;text-align:center}"
            + "</style></head><body>"
            + "<h1>OpenTV Stick</h1><p>Live wallpaper &amp; remote companion</p>"
            + "<div class='card'><div class='dpad'>"
            + "<div></div><button onclick=\"k('up')\">▲</button><div></div>"
            + "<button onclick=\"k('left')\">◀</button><button class='ok' onclick=\"k('select')\">OK</button><button onclick=\"k('right')\">▶</button>"
            + "<div></div><button onclick=\"k('down')\">▼</button><div></div>"
            + "</div><div class='row'><button onclick=\"k('back')\">← Back</button></div></div>"
            + "<div class='card'><input type='file' id='f' accept='image/*' onchange='up()'/>"
            + "<div class='row'><button onclick='clr()'>Reset Ambient Glow</button></div><div id='st'></div></div>"
            + "<script>"
            + "function k(c){fetch('/api/remote',{method:'POST',body:c})}"
            + "async function up(){const f=document.getElementById('f').files[0];if(!f)return;"
            + "document.getElementById('st').textContent='Uploading...';"
            + "const r=await fetch('/api/wallpaper',{method:'POST',body:await f.arrayBuffer()});"
            + "document.getElementById('st').textContent=r.ok?'Wallpaper live on TV!':'Failed'}"
            + "async function clr(){await fetch('/api/wallpaper-clear',{method:'POST'});"
            + "document.getElementById('st').textContent='Reset to Ambient Glow'}"
            + "</script></body></html>";
}
