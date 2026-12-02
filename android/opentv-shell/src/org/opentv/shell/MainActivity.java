package org.opentv.shell;

import android.app.Activity;
import android.app.role.RoleManager;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.pm.ResolveInfo;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.SystemClock;
import android.provider.Settings;
import android.view.KeyEvent;
import android.view.View;
import android.view.WindowManager;

import java.io.File;

/**
 * OpenTV Zero-Bloat Android TV Shell Activity.
 * Runs cleanly on Android 5.0–15 TV sticks (including OpenGL ES 2.0 Mali-450 sticks like MiTV-AESP0).
 */
public final class MainActivity extends Activity {
    private static final int REQ_ROLE_HOME = 4091;
    private OpenTvView tvView;
    private CompanionServer companion;
    private long roleRequestStartedMs = 0L;
    private String pendingFallbackHomePkg = null;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_FULLSCREEN);

        tvView = new OpenTvView(this);
        setContentView(tvView);
        tvView.requestFocus();

        companion = new CompanionServer(getFilesDir(), new CompanionServer.Listener() {
            @Override
            public void onRemoteKey(final String key) {
                runOnUiThread(() -> tvView.handleRemoteCommand(key));
            }

            @Override
            public void onWallpaperUpdated(final File file) {
                runOnUiThread(() -> tvView.loadWallpaperFile(file));
            }

            @Override
            public void onWallpaperCleared() {
                runOnUiThread(() -> tvView.clearWallpaper());
            }
        });
        companion.start();
        tvView.setCompanionUrl(companion.getUrl());

        // Restore persisted custom wallpaper if present
        File wp = companion.getWallpaperFile();
        if (wp.exists()) {
            tvView.loadWallpaperFile(wp);
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        if (tvView != null) {
            tvView.setSystemUiVisibility(
                    View.SYSTEM_UI_FLAG_FULLSCREEN
                            | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                            | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
            );
            tvView.refreshSettingsState();
            tvView.requestFocus();
            tvView.invalidate();
        }
    }

    /**
     * Prompts Android TV to set OpenTV as the default Home launcher.
     * Uses Android 10+ RoleManager first; if Android TV's PermissionController silently dismisses
     * the dialog, automatically opens the current launcher's App Info screen so the user can tap
     * "Clear defaults" (or falls back to Android's Home chooser).
     */
    public void requestDefaultHomeLauncher() {
        String currentHomePkg = getCurrentDefaultHomePackage();
        if (getPackageName().equals(currentHomePkg)) {
            if (tvView != null) {
                tvView.showToastMessage("OpenTV is already your Default Home!");
                tvView.refreshSettingsState();
            }
            return;
        }

        if (Build.VERSION.SDK_INT >= 29) {
            try {
                RoleManager rm = getSystemService(RoleManager.class);
                if (rm != null && rm.isRoleAvailable(RoleManager.ROLE_HOME) && !rm.isRoleHeld(RoleManager.ROLE_HOME)) {
                    pendingFallbackHomePkg = currentHomePkg;
                    roleRequestStartedMs = SystemClock.uptimeMillis();
                    startActivityForResult(rm.createRequestRoleIntent(RoleManager.ROLE_HOME), REQ_ROLE_HOME);
                    return;
                }
            } catch (Throwable ignored) {
            }
        }
        openFallbackLauncherPicker(currentHomePkg);
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode == REQ_ROLE_HOME) {
            long elapsed = SystemClock.uptimeMillis() - roleRequestStartedMs;
            String fallbackPkg = pendingFallbackHomePkg;
            pendingFallbackHomePkg = null;

            if (resultCode == RESULT_OK || getPackageName().equals(getCurrentDefaultHomePackage())) {
                if (tvView != null) {
                    tvView.showToastMessage("OpenTV is now your Default Home!");
                    tvView.refreshSettingsState();
                }
            } else if (elapsed < 450L) {
                // Android TV's PermissionController dismissed ROLE_HOME immediately without showing UI
                openFallbackLauncherPicker(fallbackPkg);
            } else if (tvView != null) {
                tvView.refreshSettingsState();
            }
        }
    }

    private void openFallbackLauncherPicker(String currentHomePkg) {
        // 1. If another launcher currently owns Home, open its App Info so the user can tap "Clear defaults"
        if (currentHomePkg != null && !currentHomePkg.isEmpty() && !currentHomePkg.equals("android")) {
            try {
                Intent appInfo = new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS);
                appInfo.setData(Uri.parse("package:" + currentHomePkg));
                startActivity(appInfo);
                if (tvView != null) {
                    tvView.showToastMessage("Tap 'Clear defaults', then press Home → OpenTV");
                }
                return;
            } catch (Throwable ignored) {
            }
        }

        // 2. Otherwise trigger the system Home chooser directly
        try {
            Intent home = new Intent(Intent.ACTION_MAIN);
            home.addCategory(Intent.CATEGORY_HOME);
            startActivity(Intent.createChooser(home, "Select Default Home Launcher"));
        } catch (Throwable e) {
            if (tvView != null) {
                tvView.showToastMessage("Run `opentv deploy --stick <ip>` to set Default Home");
            }
        }
    }

    public String getCurrentDefaultHomePackage() {
        try {
            Intent home = new Intent(Intent.ACTION_MAIN);
            home.addCategory(Intent.CATEGORY_HOME);
            ResolveInfo ri = getPackageManager().resolveActivity(home, PackageManager.MATCH_DEFAULT_ONLY);
            if (ri != null && ri.activityInfo != null) {
                return ri.activityInfo.packageName;
            }
        } catch (Throwable ignored) {
        }
        return "";
    }

    public String getCurrentDefaultHomeLabel() {
        try {
            Intent home = new Intent(Intent.ACTION_MAIN);
            home.addCategory(Intent.CATEGORY_HOME);
            PackageManager pm = getPackageManager();
            ResolveInfo ri = pm.resolveActivity(home, PackageManager.MATCH_DEFAULT_ONLY);
            if (ri != null && ri.activityInfo != null) {
                if (getPackageName().equals(ri.activityInfo.packageName)) {
                    return "OpenTV";
                }
                CharSequence cs = ri.loadLabel(pm);
                if (cs != null && cs.length() > 0) return cs.toString();
                return ri.activityInfo.packageName;
            }
        } catch (Throwable ignored) {
        }
        return "System";
    }

    @Override
    public boolean onKeyDown(int keyCode, KeyEvent event) {
        if (tvView != null && tvView.handleKey(keyCode)) {
            return true;
        }
        return super.onKeyDown(keyCode, event);
    }

    @Override
    protected void onDestroy() {
        if (companion != null) companion.stop();
        super.onDestroy();
    }
}
