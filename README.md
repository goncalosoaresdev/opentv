# OpenTV

[![CI](https://github.com/goncalosoaresdev/opentv/actions/workflows/ci.yml/badge.svg)](https://github.com/goncalosoaresdev/opentv/actions/workflows/ci.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-MIT)

**OpenTV** is an ultra-fast, zero-bloat, open-source TV OS and Rust framework inspired by Laravel/Blade. It runs smoothly on everything from **$25 GLES 2.0 Android TV sticks** (Zero-Flash Wi-Fi Shell, **37 KB APK**, **13.6 MB RAM**, 60 FPS with 0 missed deadlines) to **bare-metal Linux TV boxes** (Immutable A/B SquashFS + native `wgpu` GPU engine).

---

## Highlights

- **Laravel/Blade DX for TV (`.blade.tv`):** Layouts (`@extends`, `@section`, `@yield`), directives (`@if`, `@foreach`, `@forelse`), components (`<x-rail-item />`), TV utility classes (`safe-area`, `glass`, `focus:glass`, `focus:scale-110`), `<10ms` hot-reload in dev, and true zero-overhead AOT Rust codegen (`compile_blade_screen!`) in release.
- **Universal TV Stick Compatibility (Zero-Flash Mode):** Compiles your `.blade.tv` views into a tiny **37 KB** native Android TV launcher APK (`android/opentv-shell`) that runs on GLES 2.0+ sticks (Xiaomi Mi TV Stick, Fire TV, Chromecast with Google TV, Onn 4K, Nvidia Shield) while preserving **4K Widevine L1 DRM** and offering reversible ad/telemetry cleanup.
- **Built-in Phone Companion & QR Pairing:** Scan a QR code right on your TV screen to control OpenTV from your phone or push a custom full-bleed ambient wallpaper over LAN—zero accounts, zero cloud.
- **One-Click Discovery & Deployment:** `opentv scan` finds TV sticks and Android TVs on your Wi-Fi in ~1.9s; `opentv flash --web` launches a browser-based installer; `opentv build:os` generates immutable A/B Linux OS bundles.

---

## Real-Hardware Benchmarks (`MiTV-AESP0` — ARM Mali-450 MP, GLES 2.0, 1 GB RAM)

Measured via `adb shell dumpsys gfxinfo` & `dumpsys meminfo` under continuous D-pad navigation:

| Metric | Stock / Unoptimized | OpenTV Optimized Shell |
| :--- | :---: | :---: |
| **APK Size** | — | **37 KB** |
| **50th percentile frame** | `34 ms` | **`8 ms`** |
| **90th / 99th percentile** | `42 ms / 46 ms` | **`18 ms / 20 ms`** |
| **Missed VSync / Frame Deadlines** | High | **`0 / 0`** |
| **Slow UI / Draw / Uploads** | `449 / 523 / —` | **`0 / 0 / 0`** |
| **GPU Memory (VRAM)** | — | **`3.61 MB`** |
| **Total Process RAM (PSS)** | `59.0 MB` | **`13.6 MB`** |

---

## Quick Start

### 1. Build the OpenTV CLI
```bash
cargo build --release -p opentv-cli
```

### 2. Discover TV Sticks on Your Wi-Fi
```bash
./target/release/opentv scan
```
```text
Subnet: 192.168.1.0/24 — scanned in 1915ms

  IP ADDRESS       DEVICE                   STATUS               SIGNALS
  ──────────────────────────────────────────────────────────────────────────────
  192.168.1.42     MiTV-AESP0               OpenTV + ADB Ready   ADB :5555, Cast :8008, OpenTV :8787

Quick deploy:  opentv deploy --stick 192.168.1.42
```

### 3. Deploy to Any Android TV / Fire TV Stick (Zero-Flash)
Enable **Developer Options → USB / Network Debugging** on your stick, then run:
```bash
./target/release/opentv deploy --stick 192.168.1.42
```
Or launch the browser-based **Web Installer**:
```bash
./target/release/opentv flash --web
```
Undo anytime with zero factory reset:
```bash
./target/release/opentv deploy --stick 192.168.1.42 --restore
```

### 4. Run the Desktop TV Simulator (Live `.blade.tv` Hot-Reload)
```bash
cargo run -p livingroom
```
Use **Arrow Keys**, **Enter**, **Esc / Backspace**, and **`I`** (Performance Inspector HUD).

---

## Writing a Screen in `.blade.tv`

```html
@extends('layouts.tv')

@section('content')
<row class="flex-1 items-center justify-between">
    <rail id="apps-rail" remember-focus class="flex-col gap-2">
        @foreach($apps as $app)
            <x-rail-item
                :id="$app.id"
                :name="$app.name"
                :icon="$app.icon"
                @focus="focus_app($app.id)"
                @select="open_app($app.id)"
            />
        @endforeach
    </rail>
</row>
@endsection
```

---

## CLI Commands

| Command | Description |
| :--- | :--- |
| `opentv scan` | Fast LAN scanner for TV sticks, Android TVs, Fire TVs & OpenTV devices (`--subnet`, `--json`) |
| `opentv deploy --stick <ip>` | Compiles `.blade.tv` views → APK, enables Private DNS ad-blocker, sets Default Home & installs over Wi-Fi ADB |
| `opentv update --stick <ip>` | Downloads signed `opentv-shell.apk` from GitHub Releases, verifies SHA-256, and updates stick(s) (`--all` supported, zero SDK needed) |
| `opentv flash --web` | Launches the browser-based Zero-CLI Web Installer (Wi-Fi Stick + WebUSB + OS Builder) |
| `opentv build:android` | Compiles `.blade.tv` views into `assets/opentv.bundle.json` and packages `opentv-shell.apk` |
| `opentv build:os --target rpi5` | Generates an Immutable A/B Read-Only SquashFS Linux OS bundle (`rpi5`, `amlogic-s905x4`, `x86_64`) |
| `opentv dev` | Starts the 60/120fps native GPU simulator with live `.blade.tv` hot-reload |
| `opentv check` | Validates all `.blade.tv` templates in `resources/views/` |
| `opentv new <name>` | Scaffolds a new Laravel-style OpenTV project |
| `opentv make:screen <Name>` | Generates a `.blade.tv` screen (plus `make:component`, `make:channel`) |
| `opentv targets` | Lists supported bare-metal OS and TV stick hardware targets |

---

## Workspace Architecture

See [ARCHITECTURE.md](ARCHITECTURE.md) for the full design specification.

| Crate / Directory | Purpose |
| :--- | :--- |
| `crates/opentv-blade` | `.blade.tv` parser, TV utility compiler, hot-reload registry, and Android bundle compiler |
| `crates/opentv-core` | Flat `SlotMap` scene graph, critically-damped springs, `taffy` + `cosmic-text` layout, router, atomic store |
| `crates/opentv-focus` | 10-foot spatial D-pad solver, per-rail/shelf focus memory, modal focus traps |
| `crates/opentv-render` | `wgpu` + `glyphon` SDF quad/glass/vector/QR GPU compositor & inspector HUD |
| `crates/opentv-assets` | Off-thread image decoder with strict VRAM/disk LRU caps (optional `remote` TLS feature) |
| `crates/opentv-companion` | Zero-bloat LAN HTTP server for phone D-pad remote & live wallpaper uploads |
| `crates/opentv-media` | `MediaBackend` trait, `mpv` JSON IPC backend, and simulated media player |
| `crates/opentv-platform` | Unified remote key mapping (HDMI-CEC, Linux `evdev`, Android `KeyEvent`) & hardware specs |
| `crates/opentv-macros` | `#[screen]`, `#[channel]`, `include_blade_views!`, and AOT `compile_blade_screen!` |
| `crates/opentv` | Public framework facade and idle-smart `ControlFlow::WaitUntil` run loop |
| `crates/opentv-cli` | Artisan CLI, LAN TV scanner, Web Installer, Zero-Flash deployer, and Immutable A/B OS builder |
| `android/opentv-shell` | 37 KB native GLES 2.0+ Android TV launcher shell powered by compiled `.blade.tv` bundles |
| `examples/livingroom` | Minimalist ambient TV OS reference application |

---

## Minimal / Bare-Metal Builds

To strip the HTTP/TLS stack (`ureq`, `rustls`, `ring`) for offline or minimal embedded builds:

```bash
cargo build --release -p opentv --no-default-features
```

Cross-build aliases are configured in [.cargo/config.toml](.cargo/config.toml) (`cargo os-arm64`, `cargo os-x86`, `cargo android-apk`, `cargo web-installer`).

---

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
