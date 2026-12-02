package org.opentv.shell;

import android.app.Activity;
import android.os.Bundle;
import android.view.KeyEvent;
import android.view.View;
import android.view.WindowManager;

import java.io.File;

/**
 * OpenTV Zero-Bloat Android TV Shell Activity.
 * Runs cleanly on Android 5.0–15 TV sticks (including OpenGL ES 2.0 Mali-450 sticks like MiTV-AESP0).
 */
public final class MainActivity extends Activity {
    private OpenTvView tvView;
    private CompanionServer companion;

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
            tvView.requestFocus();
            tvView.invalidate();
        }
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
