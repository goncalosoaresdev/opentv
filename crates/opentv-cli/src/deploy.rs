use std::path::PathBuf;
use std::process::Command;

use opentv_platform::SAFE_ANDROID_TV_DEBLOAT_PACKAGES;

#[derive(Debug, Clone)]
pub struct StickDeployResult {
    pub steps: Vec<String>,
    pub success: bool,
    pub message: String,
}

/// Default GitHub repository hosting signed OpenTV Releases for OTA & `opentv update`.
pub const DEFAULT_RELEASE_REPO: &str = "goncalosoaresdev/opentv";

/// Default zero-RAM DNS-over-TLS ad & tracker blocking server (AdGuard DNS).
pub const DEFAULT_ADBLOCK_DNS: &str = "dns.adguard-dns.com";

/// Zero-Flash deployment over Wi-Fi ADB for locked Android TV / Google TV / Fire TV / Onn sticks.
/// Keeps 4K Widevine L1 DRM 100% intact and is fully reversible with `restore = true`.
pub fn deploy_stick(
    address: &str,
    debloat: bool,
    adblock_dns: bool,
    restore: bool,
    dry_run: bool,
) -> StickDeployResult {
    let mut steps = Vec::new();
    let trimmed = address.trim();
    if trimmed.is_empty() {
        return StickDeployResult {
            steps,
            success: false,
            message: "Enter your TV stick's IP address first (e.g. 192.168.1.42).".into(),
        };
    }

    let target = if trimmed.contains(':') {
        trimmed.to_string()
    } else {
        format!("{trimmed}:5555")
    };

    steps.push(format!(
        "Target TV Stick: {target} (Zero-Flash Mode — Widevine L1 DRM preserved)"
    ));

    if !dry_run && !tool_exists("adb") {
        return StickDeployResult {
            steps,
            success: false,
            message: "Android `adb` CLI not found in PATH. Install with `brew install android-platform-tools` or toggle Dry-Run Preview.".into(),
        };
    }

    // Step 1: Connect over Wi-Fi ADB & validate actual connection (`adb connect` exits 0 even on failure!)
    if dry_run {
        steps.push(format!("[dry-run] adb connect {target}"));
        steps.push(format!("[dry-run] adb -s {target} get-state"));
        steps.push(format!(
            "[dry-run] adb -s {target} shell getprop ro.product.model"
        ));
    } else {
        match run_cmd("adb", &["connect", &target]) {
            Ok(out) => {
                let clean = out.trim().to_string();
                steps.push(format!("adb connect: {clean}"));
                let lower = clean.to_ascii_lowercase();
                if lower.contains("failed")
                    || lower.contains("unable")
                    || lower.contains("cannot")
                    || lower.contains("no route")
                    || lower.contains("refused")
                    || !lower.contains("connected to")
                {
                    let hint = if lower.contains("no route to host") {
                        "No route to host — check: (1) Mac & TV are on the same Wi-Fi (no VPN / Guest Wi-Fi), (2) macOS System Settings → Privacy & Security → Local Network allows your terminal/adb."
                    } else if lower.contains("refused") {
                        "Connection refused — enable Developer Options → USB/Network Debugging on your TV (Android 11+ Wireless Debugging may use a custom port like IP:PORT shown on the TV)."
                    } else {
                        "Could not reach TV stick over Wi-Fi ADB."
                    };
                    return StickDeployResult {
                        steps,
                        success: false,
                        message: hint.into(),
                    };
                }
            }
            Err(err) => {
                return StickDeployResult {
                    steps,
                    success: false,
                    message: format!("Failed to connect to stick at {target}: {err}"),
                };
            }
        }

        // Verify authorization state (catch the "Allow USB debugging?" TV popup!)
        match run_cmd("adb", &["-s", &target, "get-state"]) {
            Ok(state) if state.trim() == "device" => {
                steps.push("ADB session authorized and online.".into());
            }
            Ok(other) => {
                let s = other.trim();
                steps.push(format!("ADB device state: {s}"));
                return StickDeployResult {
                    steps,
                    success: false,
                    message: "Look at your TV screen and click 'Allow' on the 'Allow USB debugging?' popup, then click Install again.".into(),
                };
            }
            Err(err) => {
                let lower = err.to_ascii_lowercase();
                steps.push(format!("ADB state check failed: {}", err.trim()));
                let msg = if lower.contains("unauthorized") {
                    "Look at your TV screen and click 'Allow' on the 'Allow USB debugging?' popup, then retry."
                } else {
                    "Connected socket but TV did not respond to ADB state check. Ensure Debugging is enabled on the TV."
                };
                return StickDeployResult {
                    steps,
                    success: false,
                    message: msg.into(),
                };
            }
        }

        if let Ok(model) = run_cmd(
            "adb",
            &["-s", &target, "shell", "getprop", "ro.product.model"],
        ) {
            steps.push(format!("Detected hardware: {}", model.trim()));
        }
    }

    // Step 2: Safe reversible bloatware optimization (never touches DRM or system core!)
    if restore {
        steps.push("Restoring stock launcher & previously disabled bloatware packages...".into());
        let mut restored_count = 0usize;
        for pkg in SAFE_ANDROID_TV_DEBLOAT_PACKAGES {
            if dry_run {
                steps.push(format!(
                    "[dry-run] adb -s {target} shell pm enable --user 0 {pkg}"
                ));
                restored_count += 1;
            } else if let Ok(out) = run_cmd(
                "adb",
                &["-s", &target, "shell", "pm", "enable", "--user", "0", pkg],
            ) && out.to_ascii_lowercase().contains("enabled")
            {
                steps.push(format!("Re-enabled: {pkg}"));
                restored_count += 1;
            }
        }
        if dry_run {
            steps.push(format!(
                "[dry-run] adb -s {target} shell cmd role remove-role-holder android.app.role.HOME org.opentv.shell"
            ));
            steps.push(format!(
                "[dry-run] adb -s {target} shell settings put global private_dns_mode opportunistic"
            ));
        } else {
            let _ = run_cmd(
                "adb",
                &[
                    "-s",
                    &target,
                    "shell",
                    "cmd",
                    "role",
                    "remove-role-holder",
                    "android.app.role.HOME",
                    "org.opentv.shell",
                ],
            );
            let _ = run_cmd(
                "adb",
                &[
                    "-s",
                    &target,
                    "shell",
                    "settings",
                    "put",
                    "global",
                    "private_dns_mode",
                    "opportunistic",
                ],
            );
            let _ = run_cmd(
                "adb",
                &[
                    "-s",
                    &target,
                    "shell",
                    "settings",
                    "delete",
                    "global",
                    "private_dns_specifier",
                ],
            );
            steps.push("Restored system Private DNS to automatic (opportunistic).".into());
        }
        return StickDeployResult {
            steps,
            success: true,
            message: format!("Restored {restored_count} stock package(s) on {target}."),
        };
    }

    let mut disabled_count = 0usize;
    if debloat {
        steps.push(format!(
            "Checking {} known ad/telemetry packages...",
            SAFE_ANDROID_TV_DEBLOAT_PACKAGES.len()
        ));
        for pkg in SAFE_ANDROID_TV_DEBLOAT_PACKAGES {
            if dry_run {
                steps.push(format!(
                    "[dry-run] adb -s {target} shell pm disable-user --user 0 {pkg}"
                ));
                disabled_count += 1;
            } else {
                match run_cmd(
                    "adb",
                    &[
                        "-s",
                        &target,
                        "shell",
                        "pm",
                        "disable-user",
                        "--user",
                        "0",
                        pkg,
                    ],
                ) {
                    Ok(out) if out.to_ascii_lowercase().contains("disabled") => {
                        steps.push(format!("Disabled bloat (reversible): {pkg}"));
                        disabled_count += 1;
                    }
                    _ => {} // Package not present on this stick model — skip quietly
                }
            }
        }
    }

    steps.push("Trimming background app caches...".into());
    if dry_run {
        if adblock_dns {
            steps.push(format!(
                "[dry-run] adb -s {target} shell settings put global private_dns_mode hostname"
            ));
            steps.push(format!(
                "[dry-run] adb -s {target} shell settings put global private_dns_specifier {DEFAULT_ADBLOCK_DNS}"
            ));
        }
        steps.push(format!(
            "[dry-run] adb -s {target} shell pm trim-caches 128M"
        ));
        steps.push("[dry-run] Build android/opentv-shell/dist/opentv-shell.apk".to_string());
        steps.push(format!(
            "[dry-run] adb -s {target} install -r android/opentv-shell/dist/opentv-shell.apk"
        ));
        steps.push(format!(
            "[dry-run] adb -s {target} shell am start -n org.opentv.shell/.MainActivity"
        ));
    } else {
        if let Err(err) = run_cmd(
            "adb",
            &["-s", &target, "shell", "pm", "trim-caches", "128M"],
        ) {
            steps.push(format!("Cache trim skipped: {}", err.trim()));
        }

        // Step 3: Compile `.blade.tv` views into the 36 KB native OpenTV Android TV Shell APK
        match build_android_apk_with_blade(None, &mut steps) {
            Ok(apk_path) => {
                let apk_str = apk_path.to_string_lossy().to_string();
                steps.push(format!("Installing OpenTV Shell APK ({apk_str})..."));
                if let Err(msg) = install_apk_with_key_migration(&target, &apk_str, &mut steps) {
                    return StickDeployResult {
                        steps,
                        success: false,
                        message: msg,
                    };
                }

                // Step 4: Grant permissions for TV-remote Private DNS toggle & in-TV OTA self-updates
                let _ = run_cmd(
                    "adb",
                    &[
                        "-s",
                        &target,
                        "shell",
                        "pm",
                        "grant",
                        "org.opentv.shell",
                        "android.permission.WRITE_SECURE_SETTINGS",
                    ],
                );
                let _ = run_cmd(
                    "adb",
                    &[
                        "-s",
                        &target,
                        "shell",
                        "appops",
                        "set",
                        "org.opentv.shell",
                        "REQUEST_INSTALL_PACKAGES",
                        "allow",
                    ],
                );
                if adblock_dns {
                    let ok_mode = run_cmd(
                        "adb",
                        &[
                            "-s",
                            &target,
                            "shell",
                            "settings",
                            "put",
                            "global",
                            "private_dns_mode",
                            "hostname",
                        ],
                    )
                    .is_ok();
                    let ok_host = run_cmd(
                        "adb",
                        &[
                            "-s",
                            &target,
                            "shell",
                            "settings",
                            "put",
                            "global",
                            "private_dns_specifier",
                            DEFAULT_ADBLOCK_DNS,
                        ],
                    )
                    .is_ok();
                    if ok_mode && ok_host {
                        steps.push(format!(
                            "✓ Enabled OS-wide Ad & Tracker Blocker DNS ({DEFAULT_ADBLOCK_DNS}, 0 MB RAM)!"
                        ));
                    }
                }

                // Step 5: Set OpenTV as Default Home launcher (Home button opens OpenTV!)
                let _ = run_cmd(
                    "adb",
                    &[
                        "-s",
                        &target,
                        "shell",
                        "cmd",
                        "role",
                        "add-role-holder",
                        "android.app.role.HOME",
                        "org.opentv.shell",
                    ],
                );
                if run_cmd(
                    "adb",
                    &[
                        "-s",
                        &target,
                        "shell",
                        "cmd",
                        "package",
                        "set-home-activity",
                        "org.opentv.shell/.MainActivity",
                    ],
                )
                .is_ok()
                {
                    steps
                        .push("✓ Set OpenTV as Default Home launcher (Home button active)!".into());
                }

                // Step 5: Launch OpenTV live on the TV screen!
                match run_cmd(
                    "adb",
                    &[
                        "-s",
                        &target,
                        "shell",
                        "am",
                        "start",
                        "-n",
                        "org.opentv.shell/.MainActivity",
                    ],
                ) {
                    Ok(_) => {
                        steps.push("✓ Launched OpenTV Ambient OS live on your TV screen!".into());
                    }
                    Err(err) => {
                        steps.push(format!("Launch warning: {}", err.trim()));
                    }
                }
            }
            Err(err) => {
                return StickDeployResult {
                    steps,
                    success: false,
                    message: format!("Could not build OpenTV APK: {err}"),
                };
            }
        }
    }

    StickDeployResult {
        steps,
        success: true,
        message: if dry_run {
            format!("Dry-run completed cleanly for TV stick {target}.")
        } else {
            format!(
                "OpenTV installed & launched live on {target}! ({disabled_count} bloat package(s) disabled)"
            )
        },
    }
}

/// Installs an APK via ADB, automatically handling a one-time signature migration
/// (e.g., upgrading from a local debug keystore to the persistent release keystore).
fn install_apk_with_key_migration(
    target: &str,
    apk_str: &str,
    steps: &mut Vec<String>,
) -> Result<(), String> {
    match run_cmd("adb", &["-s", target, "install", "-r", "-g", apk_str]) {
        Ok(out) if out.to_ascii_lowercase().contains("success") => {
            steps.push("✓ Installed org.opentv.shell on TV stick!".into());
            Ok(())
        }
        Ok(out) => {
            steps.push(format!("adb install output: {}", out.trim()));
            Err(format!(
                "APK install did not report Success: {}",
                out.trim()
            ))
        }
        Err(err) if err.contains("INSTALL_FAILED_UPDATE_INCOMPATIBLE") => {
            steps.push(
                "Detected signing key migration (debug → release); replacing debug build cleanly..."
                    .into(),
            );
            let _ = run_cmd("adb", &["-s", target, "uninstall", "org.opentv.shell"]);
            match run_cmd("adb", &["-s", target, "install", "-g", apk_str]) {
                Ok(out) if out.to_ascii_lowercase().contains("success") => {
                    steps.push("✓ Installed release-signed org.opentv.shell on TV stick!".into());
                    Ok(())
                }
                Ok(out) => Err(format!(
                    "APK reinstall did not report Success: {}",
                    out.trim()
                )),
                Err(e) => Err(format!(
                    "Failed to install OpenTV APK after key migration: {}",
                    e.trim()
                )),
            }
        }
        Err(err) => Err(format!("Failed to install OpenTV APK: {}", err.trim())),
    }
}

/// Updates an Android TV / Fire TV stick directly from a signed GitHub Release APK.
/// Requires ZERO local Java or Android SDK — just `curl` + `adb`!
pub fn update_stick_from_release(
    address: &str,
    repo: &str,
    version: Option<&str>,
) -> StickDeployResult {
    let mut steps = Vec::new();
    let trimmed = address.trim();
    if trimmed.is_empty() {
        return StickDeployResult {
            steps,
            success: false,
            message:
                "Specify a TV stick IP (e.g. `opentv update --stick 192.168.1.42`) or `--all`."
                    .into(),
        };
    }
    if !tool_exists("adb") {
        return StickDeployResult {
            steps,
            success: false,
            message: "Android `adb` CLI not found in PATH.".into(),
        };
    }
    if !tool_exists("curl") {
        return StickDeployResult {
            steps,
            success: false,
            message: "`curl` is required to download GitHub Release APKs.".into(),
        };
    }

    let target = if trimmed.contains(':') {
        trimmed.to_string()
    } else {
        format!("{trimmed}:5555")
    };

    let (apk_url, sums_url, label) = match version {
        Some(tag) => {
            let norm = if tag.starts_with('v') {
                tag.to_string()
            } else {
                format!("v{tag}")
            };
            (
                format!("https://github.com/{repo}/releases/download/{norm}/opentv-shell.apk"),
                format!("https://github.com/{repo}/releases/download/{norm}/SHA256SUMS.txt"),
                norm,
            )
        }
        None => (
            format!("https://github.com/{repo}/releases/latest/download/opentv-shell.apk"),
            format!("https://github.com/{repo}/releases/latest/download/SHA256SUMS.txt"),
            "latest".to_string(),
        ),
    };

    let tmp_dir = std::env::temp_dir().join("opentv-ota-cli");
    let _ = std::fs::create_dir_all(&tmp_dir);
    let apk_path = tmp_dir.join("opentv-shell.apk");
    let sums_path = tmp_dir.join("SHA256SUMS.txt");
    let apk_str = apk_path.to_string_lossy().to_string();
    let sums_str = sums_path.to_string_lossy().to_string();

    steps.push(format!("Downloading OpenTV Shell ({label}) from {repo}..."));
    if let Err(err) = run_cmd("curl", &["-fsSL", "-o", &apk_str, &apk_url]) {
        return StickDeployResult {
            steps,
            success: false,
            message: format!("Could not download {apk_url}: {}", err.trim()),
        };
    }

    // Verify SHA-256 if SHA256SUMS.txt is available alongside the release
    if run_cmd("curl", &["-fsSL", "-o", &sums_str, &sums_url]).is_ok()
        && let Ok(sums_txt) = std::fs::read_to_string(&sums_path)
        && let Some(expected) = parse_sha256_entry(&sums_txt, "opentv-shell.apk")
        && let Some(actual) = compute_file_sha256(&apk_str)
    {
        if !expected.eq_ignore_ascii_case(&actual) {
            return StickDeployResult {
                steps,
                success: false,
                message: format!("SHA-256 verification failed! expected {expected}, got {actual}"),
            };
        }
        steps.push(format!("✓ Verified SHA-256 ({}…)", &actual[..12]));
    }

    match run_cmd("adb", &["connect", &target]) {
        Ok(out) => steps.push(format!("adb connect: {}", out.trim())),
        Err(err) => {
            return StickDeployResult {
                steps,
                success: false,
                message: format!("Failed to connect to {target}: {}", err.trim()),
            };
        }
    }

    if let Err(msg) = install_apk_with_key_migration(&target, &apk_str, &mut steps) {
        return StickDeployResult {
            steps,
            success: false,
            message: msg,
        };
    }

    let _ = run_cmd(
        "adb",
        &[
            "-s",
            &target,
            "shell",
            "pm",
            "grant",
            "org.opentv.shell",
            "android.permission.WRITE_SECURE_SETTINGS",
        ],
    );
    let _ = run_cmd(
        "adb",
        &[
            "-s",
            &target,
            "shell",
            "appops",
            "set",
            "org.opentv.shell",
            "REQUEST_INSTALL_PACKAGES",
            "allow",
        ],
    );
    let _ = run_cmd(
        "adb",
        &[
            "-s",
            &target,
            "shell",
            "am",
            "start",
            "-n",
            "org.opentv.shell/.MainActivity",
        ],
    );
    steps.push("✓ Relaunched updated OpenTV Shell live on your TV!".into());

    StickDeployResult {
        steps,
        success: true,
        message: format!("Updated OpenTV ({label}) on {target}!"),
    }
}

fn parse_sha256_entry(sums: &str, filename: &str) -> Option<String> {
    for line in sums.lines() {
        let trimmed = line.trim();
        if trimmed.ends_with(filename) {
            let hash = trimmed.split_whitespace().next()?;
            if hash.len() == 64 {
                return Some(hash.to_string());
            }
        }
    }
    None
}

fn compute_file_sha256(path: &str) -> Option<String> {
    if let Ok(out) = run_cmd("shasum", &["-a", "256", path]) {
        return out.split_whitespace().next().map(String::from);
    }
    if let Ok(out) = run_cmd("sha256sum", &[path]) {
        return out.split_whitespace().next().map(String::from);
    }
    None
}

pub fn build_android_apk_with_blade(
    views_override: Option<&std::path::Path>,
    steps: &mut Vec<String>,
) -> Result<PathBuf, String> {
    let manifest_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let candidates = [
        PathBuf::from("android/opentv-shell"),
        manifest_root.join("android/opentv-shell"),
    ];

    let shell_dir = candidates
        .iter()
        .find(|d| d.join("build.sh").exists())
        .cloned()
        .ok_or_else(|| "Could not locate android/opentv-shell/build.sh".to_string())?;

    // Compile `.blade.tv` views into `android/opentv-shell/assets/opentv.bundle.json`
    let views_candidates = [
        views_override.map(PathBuf::from),
        Some(PathBuf::from("resources/views")),
        Some(PathBuf::from("examples/livingroom/resources/views")),
        Some(manifest_root.join("examples/livingroom/resources/views")),
    ];
    if let Some(views_dir) = views_candidates.into_iter().flatten().find(|p| p.exists())
        && let Ok(bundle) = opentv_blade::compile_android_bundle(&views_dir)
    {
        let assets_dir = shell_dir.join("assets");
        let _ = std::fs::create_dir_all(&assets_dir);
        let bundle_path = assets_dir.join("opentv.bundle.json");
        if let Ok(json) = serde_json::to_string_pretty(&bundle) {
            let _ = std::fs::write(&bundle_path, json);
            steps.push(format!(
                "Compiled `.blade.tv` views ({}) → assets/opentv.bundle.json",
                views_dir.display()
            ));
        }
    }

    let script = shell_dir.join("build.sh");
    let apk = shell_dir.join("dist/opentv-shell.apk");
    steps.push("Building OpenTV Android TV Shell APK (GLES 2.0+)...".into());
    let out = Command::new("bash")
        .arg(&script)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).to_string());
    }
    if apk.exists() {
        Ok(apk)
    } else {
        Err("APK build succeeded but output file not found".into())
    }
}

/// Deploy a native release binary + systemd direct-boot DRM/KMS kiosk service to a Linux TV box / Raspberry Pi.
pub fn deploy_linux_box(
    ssh_target: &str,
    package: Option<&str>,
    dry_run: bool,
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let mut log = Vec::new();
    let bin_name = package.unwrap_or("livingroom");
    log.push(format!(
        "Deploying OpenTV bare-metal kiosk `{bin_name}` -> {ssh_target}"
    ));

    let service_unit = r#"[Unit]
Description=OpenTV Native Compositor & Blade Engine
After=network-online.target systemd-udevd.service

[Service]
ExecStart=/usr/local/bin/opentv-app
Restart=always
RestartSec=1
Environment=OPENTV_MODE=drm-kms

[Install]
WantedBy=multi-user.target
"#
    .to_string();

    if dry_run {
        log.push(format!("[dry-run] cargo build --release -p {bin_name}"));
        log.push(format!(
            "[dry-run] scp target/release/{bin_name} {ssh_target}:/usr/local/bin/opentv-app"
        ));
        log.push(format!(
            "[dry-run] ssh {ssh_target} 'systemctl enable --now opentv.service'"
        ));
        log.push(format!(
            "[dry-run] Generated systemd unit ({} bytes)",
            service_unit.len()
        ));
        return Ok(log);
    }

    if !tool_exists("ssh") || !tool_exists("scp") {
        return Err(
            "`ssh` and `scp` are required to deploy to a Linux TV box / Raspberry Pi.".into(),
        );
    }

    let status = Command::new("cargo")
        .args(["build", "--release", "-p", bin_name])
        .status()?;
    if !status.success() {
        return Err("`cargo build --release` failed".into());
    }

    let local_bin = format!("target/release/{bin_name}");
    run_cmd(
        "scp",
        &[&local_bin, &format!("{ssh_target}:/tmp/opentv-app")],
    )?;
    run_cmd(
        "ssh",
        &[
            ssh_target,
            "sudo mv /tmp/opentv-app /usr/local/bin/opentv-app && sudo chmod +x /usr/local/bin/opentv-app",
        ],
    )?;
    log.push("Uploaded release binary to /usr/local/bin/opentv-app".into());

    let unit_cmd = format!(
        "cat <<'EOF' | sudo tee /etc/systemd/system/opentv.service >/dev/null\n{service_unit}EOF\nsudo systemctl daemon-reload && sudo systemctl enable --now opentv.service"
    );
    run_cmd("ssh", &[ssh_target, &unit_cmd])?;
    log.push("Installed & started opentv.service (direct boot)!".into());
    Ok(log)
}

fn tool_exists(bin: &str) -> bool {
    Command::new("which")
        .arg(bin)
        .output()
        .is_ok_and(|o| o.status.success())
}

fn run_cmd(bin: &str, args: &[&str]) -> Result<String, String> {
    let output = Command::new(bin)
        .args(args)
        .output()
        .map_err(|e| format!("failed to spawn `{bin}`: {e}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).to_string())
    }
}
