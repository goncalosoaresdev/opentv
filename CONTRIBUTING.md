# Contributing to OpenTV

Thanks for your interest in contributing to **OpenTV**!

## Development Prerequisites

- **Rust 1.88+** (`rustup`, `clippy`, `rustfmt`)
- **Optional (Android TV Shell):** Java 17+ and Android SDK (`build-tools` + `platforms/android-35`)

## Local Verification Checklist

Before opening a pull request, make sure all checks pass cleanly:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo check -p opentv-assets --no-default-features
cargo check -p opentv --no-default-features
```

If you modified `android/opentv-shell/` or `crates/opentv-blade/src/bundle.rs`, also verify the Android APK build:

```bash
cargo run -p opentv-cli -- build:android
```

## Design Principles

- **10-foot UI first:** Every screen must be effortless with a 5-button TV D-pad (`Up`, `Down`, `Left`, `Right`, `Select`, `Back`).
- **Low-end stick budgets:** Keep memory, draw calls, and APK/binary sizes ruthlessly lean so `$25` GLES 2.0 sticks run at a locked 60 FPS.
- **Widevine L1 safety:** Zero-Flash stick tooling must remain 100% reversible and never touch DRM partitions or keys.
