mod deploy;
mod discover;
mod os_builder;
mod web_installer;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use clap::{Parser, Subcommand};
use opentv_platform::TargetHardware;

#[derive(Parser)]
#[command(
    name = "opentv",
    version,
    about = "Artisan-style CLI for OpenTV — the Blade-native Rust TV OS framework"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Scaffold a brand-new Laravel-style OpenTV project
    New {
        /// Project directory name (e.g. my-tv-os)
        name: String,
    },
    /// Launch the 60/120fps TV Simulator with live <10ms .blade.tv hot-reload
    Dev {
        /// Optional package/example name inside a Cargo workspace
        #[arg(short, long)]
        package: Option<String>,
    },
    /// Validate all .blade.tv templates in resources/views/
    Check {
        /// Path to views directory
        #[arg(default_value = "resources/views")]
        views: PathBuf,
    },
    /// Generate a new .blade.tv screen (Laravel Artisan style)
    #[command(name = "make:screen")]
    MakeScreen {
        /// Screen name (e.g. Settings or movie/detail)
        name: String,
    },
    /// Generate a new reusable <x-name> Blade TV component
    #[command(name = "make:component")]
    MakeComponent {
        /// Component name (e.g. poster-card)
        name: String,
    },
    /// Generate a new Laravel-style Channel media provider
    #[command(name = "make:channel")]
    MakeChannel {
        /// Channel name (e.g. Jellyfin or Iptv)
        name: String,
    },
    /// Deploy over Wi-Fi to a locked TV stick (Zero-Flash ADB) or Linux TV box / Raspberry Pi (SSH)
    Deploy {
        /// Android TV / Fire TV / Onn stick IP address (e.g. 192.168.1.42)
        #[arg(long)]
        stick: Option<String>,
        /// Linux TV box / Raspberry Pi SSH destination (e.g. pi@opentv.local)
        #[arg(long)]
        pi: Option<String>,
        /// Optional workspace package to build for Linux deployment
        #[arg(short, long)]
        package: Option<String>,
        /// Apply safe, reversible bloatware cleanup on Android/Fire sticks (keeps Widevine L1!)
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
        debloat: bool,
        /// Enable zero-RAM OS-wide Ad & Tracker Blocker via Private DNS (dns.adguard-dns.com)
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
        adblock_dns: bool,
        /// Undo debloat and restore stock launcher/packages on a stick
        #[arg(long)]
        restore: bool,
        /// Preview exact deployment steps without mutating hardware
        #[arg(long)]
        dry_run: bool,
    },
    /// Build a reproducible Immutable A/B Read-Only SquashFS Linux OS bundle
    #[command(name = "build:os")]
    BuildOs {
        /// Target hardware: rpi5, amlogic-s905x4, x86_64 (comma-separated supported)
        #[arg(long, default_value = "rpi5")]
        target: String,
        /// Output directory for generated OS bundles
        #[arg(long, default_value = "dist/os")]
        out: PathBuf,
        /// App binary name inside the OS image
        #[arg(long, default_value = "livingroom")]
        app: String,
    },
    /// Compile `.blade.tv` views into the 36 KB Android TV Shell APK (GLES 2.0+ sticks)
    #[command(name = "build:android")]
    BuildAndroid {
        /// Directory containing `.blade.tv` views to compile into the APK bundle
        #[arg(long, default_value = "examples/livingroom/resources/views")]
        views: PathBuf,
    },
    /// Launch the browser-based Zero-CLI OpenTV Web Installer (WebUSB + Wi-Fi Stick Setup)
    Flash {
        /// Launch the local browser Web Installer UI
        #[arg(long)]
        web: bool,
        /// Port for the local Web Installer server
        #[arg(long, default_value_t = 4173)]
        port: u16,
    },
    /// Update TV stick(s) over Wi-Fi directly from signed GitHub Releases (no local SDK required!)
    Update {
        /// Target TV stick IP address (e.g. 192.168.1.42)
        #[arg(long)]
        stick: Option<String>,
        /// Auto-discover and update every ADB-ready TV stick on your Wi-Fi network
        #[arg(long)]
        all: bool,
        /// Optional release tag to install (e.g. v0.0.1); defaults to latest GitHub Release
        #[arg(long)]
        version: Option<String>,
        /// GitHub repository hosting releases
        #[arg(long, default_value = deploy::DEFAULT_RELEASE_REPO)]
        repo: String,
    },
    /// Scan the local network to find TV sticks, Android TVs, Fire TVs & active OpenTV devices
    #[command(alias = "discover")]
    Scan {
        /// Optional /24 subnet prefix override (e.g. 192.168.1)
        #[arg(long)]
        subnet: Option<String>,
        /// Per-host TCP probe timeout in milliseconds
        #[arg(long, default_value_t = 220)]
        timeout_ms: u64,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// List all supported bare-metal OS and Zero-Flash TV stick hardware targets
    Targets,
}

fn main() {
    let cli = Cli::parse();
    let res = match cli.command {
        Commands::New { name } => cmd_new(&name),
        Commands::Dev { package } => cmd_dev(package.as_deref()),
        Commands::Check { views } => cmd_check(&views),
        Commands::MakeScreen { name } => cmd_make_screen(&name),
        Commands::MakeComponent { name } => cmd_make_component(&name),
        Commands::MakeChannel { name } => cmd_make_channel(&name),
        Commands::Deploy {
            stick,
            pi,
            package,
            debloat,
            adblock_dns,
            restore,
            dry_run,
        } => cmd_deploy(
            stick.as_deref(),
            pi.as_deref(),
            package.as_deref(),
            debloat,
            adblock_dns,
            restore,
            dry_run,
        ),
        Commands::BuildOs { target, out, app } => cmd_build_os(&target, &out, &app),
        Commands::BuildAndroid { views } => cmd_build_android(&views),
        Commands::Flash { web, port } => cmd_flash(web, port),
        Commands::Update {
            stick,
            all,
            version,
            repo,
        } => cmd_update(stick.as_deref(), all, version.as_deref(), &repo),
        Commands::Scan {
            subnet,
            timeout_ms,
            json,
        } => cmd_scan(subnet.as_deref(), timeout_ms, json),
        Commands::Targets => cmd_targets(),
    };

    if let Err(err) = res {
        eprintln!("Error: {err}");
        std::process::exit(1);
    }
}

fn cmd_deploy(
    stick: Option<&str>,
    pi: Option<&str>,
    package: Option<&str>,
    debloat: bool,
    adblock_dns: bool,
    restore: bool,
    dry_run: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(addr) = stick {
        let res = deploy::deploy_stick(addr, debloat, adblock_dns, restore, dry_run);
        for step in &res.steps {
            println!("  • {step}");
        }
        if res.success {
            println!("✓ {}", res.message);
            return Ok(());
        } else {
            return Err(res.message.into());
        }
    }

    if let Some(ssh) = pi {
        let steps = deploy::deploy_linux_box(ssh, package, dry_run)?;
        for s in steps {
            println!("  • {s}");
        }
        return Ok(());
    }

    Err(
        "Specify either `--stick <ip>` (Android/Fire stick) or `--pi <user@host>` (Linux TV box)."
            .into(),
    )
}

fn cmd_build_os(target: &str, out: &Path, app: &str) -> Result<(), Box<dyn std::error::Error>> {
    for raw in target.split(',') {
        let id = raw.trim();
        let Some(hw) = TargetHardware::from_id(id) else {
            return Err(format!(
                "Unknown target `{id}`. Run `opentv targets` to see supported hardware."
            )
            .into());
        };
        let summary = os_builder::build_os_bundle(hw, out, app)?;
        println!(
            "✓ Built Immutable A/B OS bundle for {} ({})",
            summary.label, summary.rust_triple
        );
        println!("  Output: {}", summary.output_dir);
        for f in &summary.files_generated {
            println!("    - {f}");
        }
    }
    Ok(())
}

fn cmd_build_android(views: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut steps = Vec::new();
    let apk = deploy::build_android_apk_with_blade(Some(views), &mut steps)?;
    for s in steps {
        println!("  • {s}");
    }
    println!("✓ Android TV APK ready: {}", apk.display());
    Ok(())
}

fn cmd_flash(web: bool, port: u16) -> Result<(), Box<dyn std::error::Error>> {
    if web {
        web_installer::serve_web_installer(port)
    } else {
        println!("Tip: Run `opentv flash --web` to launch the one-click browser Web Installer!");
        println!(
            "     Or run `opentv build:os --target rpi5` to generate an Immutable A/B OS bundle."
        );
        Ok(())
    }
}

fn cmd_update(
    stick: Option<&str>,
    all: bool,
    version: Option<&str>,
    repo: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let targets: Vec<String> = if all {
        println!("Scanning LAN for ADB-ready TV sticks to update...");
        let report = discover::scan_network(None, 220);
        let found: Vec<String> = report
            .devices
            .into_iter()
            .filter(|d| d.adb_ready)
            .map(|d| d.ip)
            .collect();
        if found.is_empty() {
            return Err(
                "No ADB-ready TV sticks found on this network. Specify `--stick <ip>` manually."
                    .into(),
            );
        }
        println!(
            "Found {} ADB-ready stick(s): {}",
            found.len(),
            found.join(", ")
        );
        found
    } else if let Some(ip) = stick {
        vec![ip.to_string()]
    } else {
        return Err("Specify `--stick <ip>` or `--all` to update TV stick(s).".into());
    };

    for ip in targets {
        let res = deploy::update_stick_from_release(&ip, repo, version);
        for step in &res.steps {
            println!("  • {step}");
        }
        if !res.success {
            return Err(res.message.into());
        }
        println!("✓ {}", res.message);
    }
    Ok(())
}

fn cmd_scan(
    subnet: Option<&str>,
    timeout_ms: u64,
    json: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    if !json {
        println!("Scanning local network for TV sticks, Android TVs & OpenTV devices...");
    }
    let report = discover::scan_network(subnet, timeout_ms);
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    if let Some(sub) = &report.subnet {
        println!(
            "Subnet: {sub} (host: {}) — scanned in {}ms\n",
            report.local_ip.as_deref().unwrap_or("unknown"),
            report.elapsed_ms
        );
    }

    if report.devices.is_empty() {
        println!("No TV sticks or smart TVs detected on this subnet.");
        println!("Tips:");
        println!("  • Make sure your Mac/PC and TV stick are on the same Wi-Fi network.");
        println!(
            "  • On Android TV / Fire TV, enable Developer Options → USB / Network Debugging."
        );
        println!("  • Or specify a subnet manually: `opentv scan --subnet 192.168.1`");
        return Ok(());
    }

    println!(
        "  {:<16} {:<24} {:<20} SIGNALS",
        "IP ADDRESS", "DEVICE", "STATUS"
    );
    println!("  {}", "─".repeat(78));
    for d in &report.devices {
        let status = if d.opentv_active && d.adb_ready {
            "OpenTV + ADB Ready"
        } else if d.adb_ready {
            "ADB Ready (Deploy!)"
        } else if d.opentv_active {
            "OpenTV Active"
        } else if d.cast_ready {
            "TV (Enable ADB)"
        } else {
            "Smart TV"
        };
        println!(
            "  {:<16} {:<24} {:<20} {}",
            d.ip,
            truncate_label(&d.name, 23),
            status,
            d.signals.join(", ")
        );
    }

    if let Some(first_adb) = report.devices.iter().find(|d| d.adb_ready) {
        println!("\nQuick deploy:  opentv deploy --stick {}", first_adb.ip);
    }
    Ok(())
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let head: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{head}…")
    }
}

fn cmd_targets() -> Result<(), Box<dyn std::error::Error>> {
    println!("Supported OpenTV Hardware Targets:");
    for hw in TargetHardware::all() {
        let s = hw.spec();
        println!(
            "  • {:<17} [{}]  {}  (min {} MB RAM, {})",
            s.id, s.mode, s.label, s.ram_floor_mb, s.video_plane
        );
    }
    Ok(())
}

fn cmd_new(name: &str) -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new(name);
    if root.exists() {
        return Err(format!("Directory `{name}` already exists").into());
    }

    fs::create_dir_all(root.join("config"))?;
    fs::create_dir_all(root.join("src"))?;
    fs::create_dir_all(root.join("resources/views/layouts"))?;
    fs::create_dir_all(root.join("resources/views/screens"))?;
    fs::create_dir_all(root.join("resources/views/components"))?;

    fs::write(
        root.join("Cargo.toml"),
        format!(
            r#"[package]
name = "{name}"
version = "0.1.0"
edition = "2024"

[dependencies]
opentv = "0.1"
"#
        ),
    )?;

    fs::write(
        root.join("config/tv.toml"),
        r#"[display]
virtual_width = 1920
virtual_height = 1080
target_fps = 60
overscan_safe_area = true

[cache]
max_vram_mb = 96
max_disk_cache_mb = 256
max_concurrent_decodes = 2

[companion]
enabled = true
port = 8787
"#,
    )?;

    fs::write(
        root.join("resources/views/layouts/tv.blade.tv"),
        r#"<screen class="bg-zinc-950 safe-area gap-6">
    <status-bar class="flex-row justify-between items-center w-full">
        <text class="text-3xl font-bold text-white">OpenTV</text>
        <clock class="text-2xl font-medium text-zinc-400" />
    </status-bar>
    <main class="flex-1 w-full">
        @yield('content')
    </main>
</screen>
"#,
    )?;

    fs::write(
        root.join("resources/views/components/poster-card.blade.tv"),
        r#"@props(['item'])
<card
    :key="$item.id"
    :accent="$item.accent"
    class="w-64 h-40 rounded-2xl p-5 justify-end focus:scale-108 focus:ring-4 focus:ring-white focus:glow-white/30 transition-spring"
>
    <text class="text-xl font-bold text-white">{{ $item.title }}</text>
    <text class="text-sm text-zinc-200">{{ $item.subtitle }}</text>
</card>
"#,
    )?;

    fs::write(
        root.join("resources/views/screens/home.blade.tv"),
        r#"@extends('layouts.tv')

@section('content')
    <swimlane remember-focus class="gap-8">
        <shelf title="Featured" class="gap-6">
            @foreach ($items as $item)
                <x-poster-card :item="$item" />
            @endforeach
        </shelf>
    </swimlane>
@endsection
"#,
    )?;

    fs::write(
        root.join("src/main.rs"),
        format!(
            r#"use opentv::prelude::*;

fn main() -> Result<(), Box<dyn std::error::Error>> {{
    OpenTv::app("{name}")
        .views_dir("resources/views")
        .config_path("config/tv.toml")
        .store_path("data/store.json")
        .routes(|r| {{
            r.screen("/", "screens.home");
        }})
        .state(|s| {{
            s.set(
                "items",
                vec![
                    Value::object([
                        ("id", Value::from("welcome")),
                        ("title", Value::from("Welcome to OpenTV")),
                        ("subtitle", Value::from("Blade + Rust GPU Engine")),
                        ("accent", Value::from("indigo-600")),
                    ]),
                    Value::object([
                        ("id", Value::from("fast")),
                        ("title", Value::from("Zero-GC 60fps")),
                        ("subtitle", Value::from("Edit .blade.tv to hot-reload")),
                        ("accent", Value::from("emerald-600")),
                    ]),
                ],
            );
        }})
        .run()
}}
"#
        ),
    )?;

    println!("Created OpenTV project `{name}`!");
    println!("  cd {name} && opentv dev");
    Ok(())
}

fn cmd_dev(package: Option<&str>) -> Result<(), Box<dyn std::error::Error>> {
    let mut cmd = Command::new("cargo");
    cmd.arg("run");
    if let Some(pkg) = package {
        cmd.arg("-p").arg(pkg);
    }
    println!("[OpenTV] Starting 60/120fps TV Simulator (with live .blade.tv hot-reload)...");
    let status = cmd.status()?;
    if !status.success() {
        return Err("Simulator exited with non-zero status".into());
    }
    Ok(())
}

fn cmd_check(views: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let reg = opentv_blade::TemplateRegistry::from_dir(views)?;
    println!(
        "[OpenTV] All .blade.tv templates in `{}` parsed cleanly! (revision #{})",
        views.display(),
        reg.revision()
    );
    Ok(())
}

fn cmd_make_screen(name: &str) -> Result<(), Box<dyn std::error::Error>> {
    let slug = to_slug(name);
    let path = PathBuf::from(format!("resources/views/screens/{slug}.blade.tv"));
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(
        &path,
        format!(
            r#"@extends('layouts.tv')

@section('content')
    <swimlane remember-focus class="gap-8">
        <text class="text-4xl font-bold text-white">{name}</text>
    </swimlane>
@endsection
"#
        ),
    )?;
    println!("Created screen: {}", path.display());
    Ok(())
}

fn cmd_make_component(name: &str) -> Result<(), Box<dyn std::error::Error>> {
    let slug = to_slug(name);
    let path = PathBuf::from(format!("resources/views/components/{slug}.blade.tv"));
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(
        &path,
        r#"@props(['title'])

<card class="w-60 h-36 rounded-2xl bg-zinc-800 p-5 justify-end focus:scale-108 focus:ring-4 focus:ring-white focus:glow-white/25 transition-spring">
    <text class="text-xl font-semibold text-white">{{ $title }}</text>
</card>
"#,
    )?;
    println!(
        "Created component: {} (use as <x-{slug} />)",
        path.display()
    );
    Ok(())
}

fn cmd_make_channel(name: &str) -> Result<(), Box<dyn std::error::Error>> {
    let snake = to_slug(name).replace('-', "_");
    let struct_name = format!("{}Channel", to_pascal(name));
    let path = PathBuf::from(format!("src/channels/{snake}.rs"));
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(
        &path,
        format!(
            r#"use opentv::prelude::*;

#[opentv::channel("{snake}")]
pub struct {struct_name};

impl Channel for {struct_name} {{
    fn id(&self) -> &str {{
        Self::CHANNEL_ID
    }}

    fn name(&self) -> &str {{
        "{name}"
    }}

    fn shelves(&self, _store: &Store) -> Vec<ChannelShelf> {{
        vec![ChannelShelf {{
            id: format!("{{}}-featured", self.id()),
            title: "{name} Featured".into(),
            items: vec![ChannelItem {{
                id: format!("{{}}-sample", self.id()),
                title: "{name} Stream".into(),
                subtitle: "4K HDR • Direct Play".into(),
                poster: String::new(),
                accent: "indigo-600".into(),
                stream_url: None,
            }}],
        }}]
    }}
}}
"#
        ),
    )?;
    println!("Created channel provider: {}", path.display());
    Ok(())
}

fn to_pascal(s: &str) -> String {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|p| !p.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().to_string() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect()
}

fn to_slug(s: &str) -> String {
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if ch.is_uppercase() {
            if i > 0 && !out.ends_with('-') && !out.ends_with('/') {
                out.push('-');
            }
            out.push(ch.to_ascii_lowercase());
        } else if ch == ' ' || ch == '_' {
            out.push('-');
        } else {
            out.push(ch);
        }
    }
    out
}
