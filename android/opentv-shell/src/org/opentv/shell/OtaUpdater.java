package org.opentv.shell;

import android.app.PendingIntent;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageInfo;
import android.content.pm.PackageInstaller;
import android.net.Uri;
import android.os.Build;
import android.provider.Settings;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.security.MessageDigest;

/**
 * Zero-dependency in-TV GitHub Releases OTA updater for OpenTV Shell.
 * Checks `repos/goncalosoaresdev/opentv/releases/latest`, verifies SHA-256 against
 * `SHA256SUMS.txt` when present, and streams the signed APK via Android PackageInstaller.
 */
public final class OtaUpdater {
    public static final String RELEASES_API =
            "https://api.github.com/repos/goncalosoaresdev/opentv/releases/latest";

    public static final class ReleaseInfo {
        public final String version;
        public final String apkUrl;
        public final String sumsUrl;

        public ReleaseInfo(String version, String apkUrl, String sumsUrl) {
            this.version = version;
            this.apkUrl = apkUrl;
            this.sumsUrl = sumsUrl;
        }
    }

    public interface CheckCallback {
        void onUpToDate(String installedVersion, String latestVersion);
        void onUpdateAvailable(String installedVersion, ReleaseInfo release);
        void onError(String message);
    }

    public interface InstallCallback {
        void onProgress(String status);
        void onInstallerLaunched();
        void onPermissionRequired();
        void onError(String message);
    }

    private OtaUpdater() {}

    public static String getInstalledVersion(Context ctx) {
        try {
            PackageInfo pi = ctx.getPackageManager().getPackageInfo(ctx.getPackageName(), 0);
            if (pi != null && pi.versionName != null && !pi.versionName.isEmpty()) {
                return stripLeadingV(pi.versionName);
            }
        } catch (Throwable ignored) {
        }
        return "0.0.1";
    }

    public static void checkForUpdate(final Context ctx, final CheckCallback cb) {
        final String installed = getInstalledVersion(ctx);
        new Thread(() -> {
            try {
                String jsonStr = httpGetString(RELEASES_API, "OpenTV-Shell/" + installed);
                JSONObject obj = new JSONObject(jsonStr);
                String tag = stripLeadingV(obj.optString("tag_name", ""));
                if (tag.isEmpty()) {
                    cb.onError("No published release found yet");
                    return;
                }

                String apkUrl = null;
                String sumsUrl = null;
                JSONArray assets = obj.optJSONArray("assets");
                if (assets != null) {
                    for (int i = 0; i < assets.length(); i++) {
                        JSONObject a = assets.getJSONObject(i);
                        String name = a.optString("name", "");
                        String dl = a.optString("browser_download_url", "");
                        if ("opentv-shell.apk".equals(name)) {
                            apkUrl = dl;
                        } else if ("SHA256SUMS.txt".equals(name)) {
                            sumsUrl = dl;
                        }
                    }
                }

                if (isNewerVersion(tag, installed)) {
                    if (apkUrl == null || apkUrl.isEmpty()) {
                        cb.onError("Release v" + tag + " has no APK asset");
                        return;
                    }
                    cb.onUpdateAvailable(installed, new ReleaseInfo(tag, apkUrl, sumsUrl));
                } else {
                    cb.onUpToDate(installed, tag);
                }
            } catch (Throwable e) {
                String msg = e.getMessage();
                cb.onError(msg != null && msg.contains("404")
                        ? "No releases published yet"
                        : "Update check failed (offline?)");
            }
        }, "opentv-ota-check").start();
    }

    public static void downloadAndInstall(
            final Context ctx,
            final ReleaseInfo release,
            final InstallCallback cb
    ) {
        if (Build.VERSION.SDK_INT >= 26 && !ctx.getPackageManager().canRequestPackageInstalls()) {
            try {
                Intent perm = new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES);
                perm.setData(Uri.parse("package:" + ctx.getPackageName()));
                perm.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                ctx.startActivity(perm);
                cb.onPermissionRequired();
                return;
            } catch (Throwable ignored) {
            }
        }

        final String installed = getInstalledVersion(ctx);
        new Thread(() -> {
            File apkFile = new File(ctx.getCacheDir(), "opentv-update.apk");
            try {
                cb.onProgress("Downloading OpenTV v" + release.version + "...");
                downloadToFile(release.apkUrl, apkFile, "OpenTV-Shell/" + installed);

                if (release.sumsUrl != null && !release.sumsUrl.isEmpty()) {
                    cb.onProgress("Verifying SHA-256 checksum...");
                    String sums = httpGetString(release.sumsUrl, "OpenTV-Shell/" + installed);
                    String expected = parseExpectedSha256(sums, "opentv-shell.apk");
                    if (expected != null) {
                        String actual = computeSha256(apkFile);
                        if (!expected.equalsIgnoreCase(actual)) {
                            apkFile.delete();
                            cb.onError("Checksum mismatch — update aborted");
                            return;
                        }
                    }
                }

                cb.onProgress("Launching installer...");
                installApkSession(ctx, apkFile);
                cb.onInstallerLaunched();
            } catch (Throwable e) {
                apkFile.delete();
                cb.onError("Install error: " + (e.getMessage() != null ? e.getMessage() : "unknown"));
            }
        }, "opentv-ota-install").start();
    }

    private static void installApkSession(Context ctx, File apkFile) throws Exception {
        PackageInstaller pi = ctx.getPackageManager().getPackageInstaller();
        PackageInstaller.SessionParams params = new PackageInstaller.SessionParams(
                PackageInstaller.SessionParams.MODE_FULL_INSTALL
        );
        params.setAppPackageName(ctx.getPackageName());
        int sessionId = pi.createSession(params);
        PackageInstaller.Session session = pi.openSession(sessionId);
        try {
            try (InputStream in = new FileInputStream(apkFile);
                 OutputStream out = session.openWrite("opentv-update.apk", 0, apkFile.length())) {
                byte[] buf = new byte[16384];
                int n;
                while ((n = in.read(buf)) > 0) {
                    out.write(buf, 0, n);
                }
                session.fsync(out);
            }

            Intent intent = new Intent(ctx, InstallResultReceiver.class);
            intent.setAction(InstallResultReceiver.ACTION_INSTALL_RESULT);
            int flags = PendingIntent.FLAG_UPDATE_CURRENT;
            if (Build.VERSION.SDK_INT >= 31) {
                flags |= PendingIntent.FLAG_MUTABLE;
            }
            PendingIntent pending = PendingIntent.getBroadcast(ctx, sessionId, intent, flags);
            session.commit(pending.getIntentSender());
        } finally {
            session.close();
        }
    }

    private static String httpGetString(String urlStr, String ua) throws Exception {
        HttpURLConnection conn = openConnectionFollowingRedirects(urlStr, ua);
        try {
            int code = conn.getResponseCode();
            if (code < 200 || code >= 300) {
                throw new Exception("HTTP " + code);
            }
            try (InputStream is = conn.getInputStream();
                 ByteArrayOutputStream baos = new ByteArrayOutputStream()) {
                byte[] buf = new byte[4096];
                int n;
                while ((n = is.read(buf)) > 0) {
                    baos.write(buf, 0, n);
                }
                return baos.toString("UTF-8");
            }
        } finally {
            conn.disconnect();
        }
    }

    private static void downloadToFile(String urlStr, File dest, String ua) throws Exception {
        HttpURLConnection conn = openConnectionFollowingRedirects(urlStr, ua);
        try {
            int code = conn.getResponseCode();
            if (code < 200 || code >= 300) {
                throw new Exception("HTTP " + code);
            }
            try (InputStream is = conn.getInputStream();
                 FileOutputStream fos = new FileOutputStream(dest)) {
                byte[] buf = new byte[16384];
                int n;
                while ((n = is.read(buf)) > 0) {
                    fos.write(buf, 0, n);
                }
            }
        } finally {
            conn.disconnect();
        }
    }

    private static HttpURLConnection openConnectionFollowingRedirects(String urlStr, String ua) throws Exception {
        String current = urlStr;
        for (int hops = 0; hops < 5; hops++) {
            HttpURLConnection conn = (HttpURLConnection) new URL(current).openConnection();
            conn.setInstanceFollowRedirects(false);
            conn.setConnectTimeout(10000);
            conn.setReadTimeout(15000);
            conn.setRequestProperty("User-Agent", ua);
            conn.setRequestProperty("Accept", "application/vnd.github+json");
            int code = conn.getResponseCode();
            if (code == 301 || code == 302 || code == 303 || code == 307 || code == 308) {
                String loc = conn.getHeaderField("Location");
                conn.disconnect();
                if (loc == null || loc.isEmpty()) throw new Exception("Empty redirect");
                current = loc;
                continue;
            }
            return conn;
        }
        throw new Exception("Too many redirects");
    }

    private static String parseExpectedSha256(String sumsText, String filename) {
        for (String line : sumsText.split("\n")) {
            String trimmed = line.trim();
            if (trimmed.endsWith(filename)) {
                String[] parts = trimmed.split("\\s+");
                if (parts.length >= 2 && parts[0].length() == 64) {
                    return parts[0];
                }
            }
        }
        return null;
    }

    private static String computeSha256(File file) throws Exception {
        MessageDigest md = MessageDigest.getInstance("SHA-256");
        try (InputStream is = new FileInputStream(file)) {
            byte[] buf = new byte[16384];
            int n;
            while ((n = is.read(buf)) > 0) {
                md.update(buf, 0, n);
            }
        }
        byte[] digest = md.digest();
        StringBuilder sb = new StringBuilder(64);
        for (byte b : digest) {
            sb.append(String.format("%02x", b & 0xFF));
        }
        return sb.toString();
    }

    public static String stripLeadingV(String raw) {
        if (raw == null) return "";
        String t = raw.trim();
        return (t.startsWith("v") || t.startsWith("V")) ? t.substring(1) : t;
    }

    public static boolean isNewerVersion(String remote, String local) {
        int[] r = parseSemver(remote);
        int[] l = parseSemver(local);
        for (int i = 0; i < 3; i++) {
            if (r[i] != l[i]) return r[i] > l[i];
        }
        return false;
    }

    private static int[] parseSemver(String v) {
        int[] out = new int[]{0, 0, 0};
        String clean = stripLeadingV(v);
        int dash = clean.indexOf('-');
        if (dash >= 0) clean = clean.substring(0, dash);
        String[] parts = clean.split("\\.");
        for (int i = 0; i < Math.min(3, parts.length); i++) {
            try {
                out[i] = Integer.parseInt(parts[i]);
            } catch (NumberFormatException ignored) {
            }
        }
        return out;
    }
}
