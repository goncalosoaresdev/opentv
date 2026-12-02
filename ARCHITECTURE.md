# OpenTV Architecture

> **Laravel DX, Blade ergonomics, Rust bare-metal performance — built from scratch for 10-foot TVs.**

## 1. Design Philosophy

Existing TV operating systems (Android TV, Fire OS, webOS, Tizen) slow down over time because they layer heavy mobile runtimes, web views, garbage-collected UI trees, ad crawlers, and unbounded disk caches onto cheap 1–2 GB RAM hardware.

OpenTV is a **TV-first Rust framework and UI engine** designed around four non-negotiable rules:

1. **Blade-Style Intuition:** Developers write `.blade.tv` templates (`@extends`, `@section`, `@yield`, `@if`, `@foreach`, `@forelse`, `@props`, `<x-component />`, `{{ $expr }}`, `@focus`, `@select`) with TV-native utility classes (`safe-area`, `focus:scale-108`, `focus:ring-4`, `focus:glow-white/30`, `transition-spring`).
2. **Zero Browser / Zero GC / Zero Bloat:** No Chromium, no DOM, no JavaScript runtime, no garbage collector. Templates compile to a flat arena-backed scene graph rendered directly on the GPU via instanced Signed Distance Field (SDF) shaders.
3. **First-Class 10-Foot Primitives:** Spatial 5-way D-pad navigation, hierarchical focus memory, modal focus traps, spring camera-follow scrolling, and hardware video underlay ("hole-punching") are core engine subsystems—never afterthoughts.
4. **Anti-Rot Budgets:** Hard VRAM, disk cache, and decode concurrency caps ensure a device performs identically on Day 1,000 as on Day 1.

---

## 2. Workspace Architecture

```text
opentv/
├── ARCHITECTURE.md
├── Cargo.toml                  # Workspace root
├── crates/
│   ├── opentv-blade/           # .blade.tv lexer, parser, AST, template resolver, utility style compiler
│   ├── opentv-core/            # Flat SlotMap scene graph, reactive state/value store, Taffy layout, springs, router
│   ├── opentv-focus/           # Spatial D-pad solver, focus scopes, focus memory, scroll-to-focus camera
│   ├── opentv-render/          # Instanced wgpu SDF renderer (quads/borders/glows/gradients), text atlas, Inspector HUD
│   ├── opentv/                 # Public user-facing facade (`use opentv::prelude::*;`) & runtime loop
│   └── opentv-cli/             # Artisan-style CLI (`opentv new`, `opentv dev`, `opentv make:*`)
└── examples/
    └── livingroom/             # Reference TV OS home screen built with .blade.tv templates
```

### Future Crates (Phases 2 & 3)
* `opentv-assets` — Off-thread image decoding, pixel-exact resizing, strict VRAM LRU texture atlas, directional D-pad prefetching.
* `opentv-media` — Zero-copy hardware video planes (`libmpv` / V4L2 DRM planes on Linux, `SurfaceView` + MediaCodec on Android TV).
* `opentv-macros` — AOT compile-time `.blade.tv` → native Rust codegen (`#[opentv::screen]`, `#[opentv::channel]`, `#[opentv::job]`).
* `opentv-platform` — Bare-metal Linux DRM/KMS + HDMI-CEC backend and Android NDK backend for locked TV sticks.

---

## 3. Dual-Mode Blade Engine (`opentv-blade`)

### Supported `.blade.tv` Syntax (Phase 1)
* **Layouts & Inheritance:** `@extends('layouts.tv')`, `@section('content') ... @endsection`, `@yield('content')`
* **Control Flow:** `@if (expr) ... @elseif (expr) ... @else ... @endif`, `@foreach ($items as $item) ... @endforeach`, `@forelse ($items as $item) ... @empty ... @endforelse`
* **Components:** `<x-poster-card :item="$item" @select="go('/movie/' . $item.id)" />` resolved from `resources/views/components/<name>.blade.tv` with `@props([...])`
* **Interpolation & Attributes:** `{{ $item.title }}`, dynamic props `:title="$shelf.title"`, static props `prefetch="5"`, remote events `@select="..."`, `@focus="..."`, `@back="..."`, `@longpress="..."`
* **Comments:** `{{-- blade comment --}}`

### Compile-Time Utility Style Engine
`class="..."` is parsed into a flat `ComputedStyle` struct (base style + `focus:` style override + spring transition config). Zero runtime CSS engine or cascade overhead:
* **Layout:** `flex`, `flex-row`, `flex-col`, `flex-1`, `items-center`, `items-start`, `items-end`, `justify-between`, `justify-center`, `justify-end`, `safe-area`
* **Sizing & Spacing:** `w-*`, `h-*`, `w-full`, `h-full`, `p-*`, `px-*`, `py-*`, `pt-*`, `pb-*`, `pl-*`, `pr-*`, `m-*`, `mx-*`, `my-*`, `mt-*`, `mb-*`, `gap-*`
* **Visuals:** `bg-<color>[/<alpha>]`, `bg-gradient-to-t`, `bg-gradient-to-r`, `rounded-*`, `ring-<n>`, `ring-<color>[/<alpha>]`, `glow-<color>[/<alpha>]`, `opacity-*`
* **Typography:** `text-xs..text-6xl`, `font-normal`, `font-medium`, `font-semibold`, `font-bold`, `text-<color>[/<alpha>]`, `truncate`
* **TV Focus Modifiers:** `focus:scale-105`, `focus:scale-108`, `focus:scale-110`, `focus:ring-*`, `focus:glow-*`, `focus:bg-*`, `focus:text-*`, `transition-spring`

### Dual Execution Strategy
* **Dev Mode (`opentv dev`):** File watcher monitors `resources/views/**/*.blade.tv`. On save, templates re-parse into the live AST and reconcile into the active scene graph in **< 10 ms** without recompiling Rust.
* **Release Mode (Phase 2 AOT):** The same AST compiles to static Rust code with compile-time field checking and zero template overhead on target hardware.

---

## 4. Scene Graph, Focus & Rendering Pipeline

### Frame Pipeline (Target: < 1.5 ms total CPU + GPU)
1. **Input:** Unified `RemoteKey` (`Up`, `Down`, `Left`, `Right`, `Select`, `Back`, `Home`, `PlayPause`, `Inspector`).
2. **Focus Resolution (`opentv-focus`):**
   * Spatial nearest-neighbor scoring along the pressed direction axis (heavily weighting primary-axis alignment and penalizing orthogonal drift).
   * Scope-aware **Focus Memory**: leaving a `<shelf>` or pushing a route remembers the last focused node ID; returning restores focus seamlessly.
   * Modal **Focus Traps**: active modals restrict spatial candidates to descendants of the modal scope.
3. **Spring Physics & Camera Follow (`opentv-core`):**
   * Critically damped springs animate `focus_t` (0.0 → 1.0), scale (`1.0 → 1.08`), focus glow intensity, and shelf/swimlane scroll offsets so the focused card stays comfortably framed inside the 10-foot safe zone.
4. **Layout (`taffy`):**
   * Computes crisp pixel bounds for the flat arena scene tree only when dirty.
5. **Instanced GPU Rendering (`opentv-render`):**
   * **Pass 1 (Quads / Cards / Focus Glows / Gradients):** All visible surfaces are packed into a contiguous `QuadInstance` GPU buffer and drawn in **1 instanced draw call** using an analytical Rounded-Box SDF fragment shader (anti-aliased corners, crisp borders/rings, soft outer focus glow, vertical/horizontal gradients).
   * **Pass 2 (Typography):** `glyphon` / `cosmic-text` renders sharp 10-foot text batches on top.
   * **Pass 3 (Inspector HUD — optional):** Press `I` to toggle live FPS, CPU/GPU frame time, draw call count, focus node overlay, and active route/template hot-reload counter.

---

## 5. Phased Roadmap

* **Phase 1 (Current):** Workspace foundation, `opentv-blade` parser + utility style engine, `opentv-core` scene graph + Taffy layout + springs, `opentv-focus` spatial D-pad & focus memory, `opentv-render` instanced `wgpu` SDF renderer + Inspector HUD, `opentv-cli` (`new`, `dev` with live `.blade.tv` hot-reload, `make:screen`, `make:component`), and `examples/livingroom`.
* **Phase 2:** AOT proc-macros (`#[opentv::screen]`, `#[opentv::channel]`), TV Router with Back-stack restoration, `opentv-assets` async image pipeline + VRAM LRU cap, and built-in QR-code phone auth.
* **Phase 3:** `opentv-media` zero-copy hardware video plane (`libmpv` / MediaCodec), HDMI-CEC remote input, `opentv deploy` (Wi-Fi ADB to Android/Fire sticks), and `opentv build:os` (immutable SquashFS A/B Linux image + WebUSB installer).
