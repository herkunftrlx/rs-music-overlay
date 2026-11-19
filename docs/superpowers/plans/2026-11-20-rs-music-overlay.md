# rs-music-overlay Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build `rs-music-overlay`, a single portable Rust Win32 click-through, non-focus-stealing top-right "Now Playing" HUD powered by Windows SMTC and software Direct2D/DirectWrite/WIC over `UpdateLayeredWindow`.

**Architecture:** Isolate pure domain logic (`config`, `layout`, `artwork`, `media`, `state`) in a testable library crate (`src/lib.rs`) decoupled from Win32/WinRT adapters. Run WinRT SMTC + WIC thumbnail decoding on a dedicated COM MTA worker thread (`src/smtc.rs`) posting immutable snapshots to the Win32 STA UI thread (`src/main.rs`), which renders premultiplied BGRA frames on a software Direct2D `IWICBitmap` (`src/render.rs`) into a reusable top-down `DIBSection` presented via `UpdateLayeredWindow`, controlled via a procedural system tray icon and global hotkeys (`src/tray.rs`).

**Tech Stack:** Rust (`edition = "2024"`, `rustc 1.99.1`), `windows = "0.62.2"` (WinRT `Media_Control` + `Storage_Streams`, Win32 Direct2D/DirectWrite/WIC/GDI/Shell/HiDpi), `serde = "1.0"`, `serde_json = "1.0"`.

**Spec:** `docs/superpowers/specs/2026-11-20-music-overlay-design.md`

---

## Global Constraints

- Pure idiomatic Rust (`edition = "2024"`, `rustc 1.99.1`), zero C/C++ files, zero game injection/hooking, zero WebView2/Node/.NET dependencies.
- Release profile: `opt-level = 3`, `lto = "thin"`, `strip = true`, `panic = "abort"`; binary entry uses `#![cfg_attr(not(test), windows_subsystem = "windows")]`.
- Window styles: `WS_POPUP` with `WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW` when locked; never steals focus, never appears in Alt+Tab or taskbar.
- Primary monitor invariant: overlay window coordinates MUST stay strictly inside Primary Monitor bounds (`\\.\DISPLAY1`, e.g. `0..1920, 0..1080`) so DWM never drops from 144 Hz to 60 Hz across secondary monitor `\\.\DISPLAY2` (`X = -1440`).
- Software rendering only (`D2D1_RENDER_TARGET_TYPE_SOFTWARE` + `IWICBitmap` `GUID_WICPixelFormat32bppPBGRA` + reusable top-down `CreateDIBSection` + `UpdateLayeredWindow(ULW_ALPHA, AC_SRC_ALPHA)`), zero GPU queue allocation, deterministic RAII cleanup.
- COM apartment isolation: STA (`COINIT_APARTMENTTHREADED`) on UI thread, MTA (`COINIT_MULTITHREADED`) on SMTC worker thread.
- Adaptive pacing: `0 Hz` (no timer) when hidden or paused-static, `10 Hz` while playing without marquee/transitions, `30 Hz` during active transitions or marquee scroll.
- Turkish tray labels (`Göster / Gizle (Ctrl+Alt+M)`, `Konumu Taşı / Kilitle (Ctrl+Alt+L)`, `Sağ Üste Sıfırla`, `Duraklatınca Gizle`, `Kaynak` -> `Tüm Medyalar` / `Sadece Spotify`, `Tema` -> `Kapak Rengi (Adaptive)` / `Koyu Cam` / `Sunset`, `Boyut` -> `Küçük` / `Orta` / `Büyük`, `Çıkış`) and full Turkish/emoji Unicode rendering (`D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT`).
- Portable config `MusicOverlayConfig.json` beside `.exe` (atomic temp-file + replace), no Windows startup registry edits, single-instance mutex `Local\DenizRsMusicOverlaySingleInstance`.

## Review Focus

1. **Empty/whitespace or Turkish/emoji-heavy SMTC metadata (`title = ""` or `"Hasret Rüzgârları 🎵"`):** Phantom sessions with blank titles must be skipped (or display `"Bilinmeyen Parça"` if active without title); Unicode strings must never panic on UTF-8 boundaries and must render intact (pinned in Tasks 4 & 7).
2. **Stale/future `LastUpdatedTime`, `position > end_time`, or `end_time == 0`:** Extrapolation must never underflow `Duration` or exceed `[0, duration]`, and zero-duration live streams must cleanly hide the progress bar without division by zero (pinned in Tasks 4 & 7).
3. **Legitimately dark album covers vs. Spotify's 33 px black SMTC letterbox frame:** Letterbox cropper must strip symmetric uniform dark frames (300×300 -> 234×234) while refusing to collapse dark/black album art below 64% of its original dimension (pinned in Task 3).
4. **Malformed/out-of-bounds config or display shrinkage (`margin_right = -9999`, truncated JSON, multi-monitor negative X):** Config loading must sanitize and clamp strictly inside the Primary Monitor `RECT` without panicking or crossing into `X < 0` (pinned in Tasks 1 & 2).
5. **Thumbnail stream failure / vanishing SMTC session / claimed global hotkey at startup:** Missing or unreadable thumbnails must fall back to the procedural music-note emblem, vanished sessions must not crash the worker, and a colliding `RegisterHotKey` (`Ctrl+Alt+M` / `Ctrl+Alt+L`) must log non-fatally and leave tray controls functional (pinned in Tasks 6 & 8).

---

## File Structure

- `Cargo.toml` — Crate metadata, `windows = "0.62.2"` exact features, `serde` + `serde_json`, release profile, `[lib]` + `[[bin]]`.
- `.gitignore` — Ignores `/target`, `MusicOverlayConfig.json`, `*.tmp`.
- `src/lib.rs` — Declares public modules (`config`, `layout`, `artwork`, `media`, `state`, `smtc`, `render`, `tray`).
- `src/config.rs` — `OverlayConfig`, `ThemeMode`, `ScalePreset`, `SourceFilter`, `Rgb`, atomic config persistence & sanitization.
- `src/layout.rs` — `Rect`, `CardMetrics`, primary-monitor anchoring, drag-to-margin conversion, strict clamping.
- `src/artwork.rs` — `RgbaImage`, symmetric black-letterbox cropper, dominant vibrant accent color extraction (HSL clamp), FNV-1a thumbnail byte hash.
- `src/media.rs` — `PlaybackStatus`, `RawSession`, `MediaTimeline`, `MediaSnapshot`, multi-session priority selection, timeline extrapolation, timestamp formatting.
- `src/state.rs` — `OverlayStateMachine`, `AnimationFrame`, `VisibilityPhase`, `MarqueeState`, `RedrawCadence`: show/hide slide/fade, track crossfade, 5s pause dim -> 300ms fade-out, manual hide, Move Mode preview, marquee scroll.
- `src/smtc.rs` — MTA COM SMTC worker thread, WinRT event subscriptions + 2s fallback poll, WIC in-memory thumbnail decode + dedup cache, `mpsc` + `WM_APP_MEDIA_UPDATE`.
- `src/render.rs` — Software Direct2D + DirectWrite + WIC `LayeredRenderer`, premultiplied BGRA `IWICBitmap`, reusable top-down `DIBSection`, `UpdateLayeredWindow`, Glass Pill + 3 themes + Move Mode frame + offscreen render helper for tests.
- `src/tray.rs` — Procedural in-memory `HICON`, `Shell_NotifyIconW` RAII tray manager, Turkish popup menu & command dispatch IDs.
- `src/main.rs` — Single-instance mutex, Per-Monitor V2 DPI, STA COM init, click-through topmost `HWND`, non-fatal hotkeys, Move Mode drag/lock, topmost watchdog, display change handling, adaptive timer loop.

---

### Task 1: Project Scaffold & Portable Config (`src/config.rs`)

**Files:**
- Create: `Cargo.toml`
- Create: `.gitignore`
- Create: `src/lib.rs`
- Create: `src/config.rs`

**Interfaces:**
- Consumes: none
- Produces:
  - `pub struct Rgb { pub r: u8, pub g: u8, pub b: u8 }`
  - `pub enum ThemeMode { Adaptive, DarkGlass, Sunset }`
  - `pub enum ScalePreset { Small, Medium, Large }` with `pub fn factor(self) -> f32` (`0.85`, `1.0`, `1.2`)
  - `pub enum SourceFilter { AllMedia, SpotifyOnly }`
  - `pub struct OverlayConfig { pub margin_right: i32, pub margin_top: i32, pub auto_hide_on_pause: bool, pub source_filter: SourceFilter, pub theme: ThemeMode, pub scale: ScalePreset }`
  - `impl OverlayConfig`:
    - `pub fn default() -> Self` (`margin_right: 20`, `margin_top: 20`, `auto_hide_on_pause: true`, `AllMedia`, `Adaptive`, `Medium`)
    - `pub fn sanitized(self) -> Self` (clamps `margin_right` and `margin_top` into `0..=16384`)
    - `pub fn from_json_or_default(raw: &str) -> Self`
    - `pub fn load_from_path(path: &Path) -> Self`
    - `pub fn save_atomic(&self, path: &Path) -> std::io::Result<()>`
    - `pub fn default_config_path() -> PathBuf` (returns `<exe_dir>/MusicOverlayConfig.json`, falling back to `./MusicOverlayConfig.json`)

- [ ] **Step 1: Initialize git repo and create `Cargo.toml`, `.gitignore`, and `src/lib.rs`**

Initialize git in `C:\Users\denizrl_\.gemini\antigravity\scratch\rs-music-overlay`, commit the existing `docs/superpowers/specs/2026-11-20-music-overlay-design.md`, and create:
- `Cargo.toml` with `name = "rs-music-overlay"`, `version = "0.1.0"`, `edition = "2024"`, `[lib]`, `[[bin]]`, `[profile.release]` (`opt-level = 3`, `lto = "thin"`, `strip = true`, `panic = "abort"`), `serde = { version = "1.0", features = ["derive"] }`, `serde_json = "1.0"`, and `windows = { version = "0.62.2", features = ["Foundation", "Foundation_Collections", "Media_Control", "Storage_Streams", "Win32_Foundation", "Win32_Graphics_Direct2D", "Win32_Graphics_Direct2D_Common", "Win32_Graphics_DirectWrite", "Win32_Graphics_Dxgi_Common", "Win32_Graphics_Gdi", "Win32_Graphics_Imaging", "Win32_System_Com", "Win32_System_LibraryLoader", "Win32_System_Threading", "Win32_UI_HiDpi", "Win32_UI_Input_KeyboardAndMouse", "Win32_UI_Shell", "Win32_UI_WindowsAndMessaging"] }`.
- `.gitignore` ignoring `/target`, `MusicOverlayConfig.json`, `*.tmp`.
- `src/lib.rs` exporting `pub mod config;`.

- [ ] **Step 2: Write failing config tests in `src/config.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_spec() {
        let cfg = OverlayConfig::default();
        assert_eq!(cfg.margin_right, 20);
        assert_eq!(cfg.margin_top, 20);
        assert!(cfg.auto_hide_on_pause);
        assert_eq!(cfg.source_filter, SourceFilter::AllMedia);
        assert_eq!(cfg.theme, ThemeMode::Adaptive);
        assert_eq!(cfg.scale, ScalePreset::Medium);
        assert!((ScalePreset::Small.factor() - 0.85).abs() < 1e-6);
        assert!((ScalePreset::Medium.factor() - 1.0).abs() < 1e-6);
        assert!((ScalePreset::Large.factor() - 1.2).abs() < 1e-6);
    }

    #[test]
    fn corrupt_or_partial_json_falls_back_cleanly() {
        let corrupt = OverlayConfig::from_json_or_default("{not valid json");
        assert_eq!(corrupt, OverlayConfig::default());

        let partial = OverlayConfig::from_json_or_default(r#"{"theme":"Sunset","margin_right":-9999}"#);
        assert_eq!(partial.theme, ThemeMode::Sunset);
        assert_eq!(partial.margin_right, 0);
        assert_eq!(partial.margin_top, 20);
        assert!(partial.auto_hide_on_pause);
    }

    #[test]
    fn atomic_save_and_reload_round_trips_without_leaving_temp_file() {
        let dir = std::env::temp_dir().join(format!("rs_music_cfg_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("MusicOverlayConfig.json");

        let cfg = OverlayConfig {
            margin_right: 42,
            margin_top: 18,
            auto_hide_on_pause: false,
            source_filter: SourceFilter::SpotifyOnly,
            theme: ThemeMode::DarkGlass,
            scale: ScalePreset::Large,
        };
        cfg.save_atomic(&path).unwrap();
        let loaded = OverlayConfig::load_from_path(&path);
        assert_eq!(loaded, cfg);
        assert!(!path.with_extension("json.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
```

- [ ] **Step 3: Run tests to verify failure**

Run: `cargo test --lib config`
Expected: FAIL (unimplemented items / compile errors in `src/config.rs`).

- [ ] **Step 4: Implement `src/config.rs`**

Implement all types and methods listed in Interfaces using `#[serde(default)]` on `OverlayConfig` so missing fields fall back to spec defaults, `sanitized()` clamping margins into `0..=16384`, and `save_atomic` writing to `<path>.tmp` then atomically replacing `<path>` (on Windows, remove/rename fallback or `std::fs::rename` after writing + syncing).

- [ ] **Step 5: Run tests to verify pass**

Run: `cargo test --lib config`
Expected: PASS (`3 passed; 0 failed`).

- [ ] **Step 6: Commit**

```powershell
git add .gitignore Cargo.toml Cargo.lock docs/superpowers/specs/2026-11-20-music-overlay-design.md src/lib.rs src/config.rs
git commit -m "feat: scaffold rs-music-overlay crate and portable config"
```

---

### Task 2: Primary Monitor Layout & Clamping (`src/layout.rs`)

**Files:**
- Create: `src/layout.rs`
- Modify: `src/lib.rs` (add `pub mod layout;`)

**Interfaces:**
- Consumes: `crate::config::ScalePreset`
- Produces:
  - `pub struct Rect { pub left: i32, pub top: i32, pub right: i32, pub bottom: i32 }` with `pub fn width(self) -> i32`, `pub fn height(self) -> i32`
  - `pub struct CardMetrics { pub scale: f32, pub card_w: f32, pub card_h: f32, pub shadow_pad: f32, pub window_w: i32, pub window_h: i32, pub corner_radius: f32, pub cover_size: f32, pub cover_inset: f32, pub cover_radius: f32, pub text_x: f32, pub text_w: f32 }`
  - `impl CardMetrics { pub fn for_scale(scale: ScalePreset) -> Self }` — scales base visual card `320.0 × 76.0`, `shadow_pad = 10.0`, `corner_radius = 16.0`, `cover_size = 56.0`, `cover_inset = 10.0`, `cover_radius = 10.0`, `text_x = 78.0`, `text_w = 228.0`; `window_w = (card_w + 2*shadow_pad).round() as i32`, `window_h = (card_h + 2*shadow_pad).round() as i32`.
  - `pub fn compute_window_pos(monitor: Rect, metrics: CardMetrics, margin_right: i32, margin_top: i32) -> (i32, i32)` — positions the **visual card** inset by `(margin_right, margin_top)` from the monitor's top-right edge (accounting for `shadow_pad`), then strictly clamps the outer layered window `RECT` inside `monitor` so `x >= monitor.left`, `x + window_w <= monitor.right`, `y >= monitor.top`, `y + window_h <= monitor.bottom`.
  - `pub fn clamp_window_pos(monitor: Rect, window_w: i32, window_h: i32, x: i32, y: i32) -> (i32, i32)`
  - `pub fn window_pos_to_margins(monitor: Rect, metrics: CardMetrics, x: i32, y: i32) -> (i32, i32)` — inverse conversion from dragged outer window `(x, y)` back to visual `(margin_right, margin_top)` clamped non-negative.

- [ ] **Step 1: Write failing layout tests in `src/layout.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;

    const PRIMARY_1080P: Rect = Rect { left: 0, top: 0, right: 1920, bottom: 1080 };

    #[test]
    fn medium_metrics_match_spec() {
        let m = CardMetrics::for_scale(ScalePreset::Medium);
        assert_eq!((m.card_w, m.card_h), (320.0, 76.0));
        assert_eq!((m.window_w, m.window_h), (340, 96));
        assert_eq!((m.cover_size, m.cover_inset, m.text_x, m.text_w), (56.0, 10.0, 78.0, 228.0));
    }

    #[test]
    fn default_top_right_anchor_leaves_exact_20px_visual_inset() {
        let m = CardMetrics::for_scale(ScalePreset::Medium);
        let (x, y) = compute_window_pos(PRIMARY_1080P, m, 20, 20);
        // Visual card left = x + 10 = 1580 -> right = 1900 (20px from 1920)
        // Visual card top  = y + 10 = 20   (20px from 0)
        assert_eq!((x, y), (1570, 10));
    }

    #[test]
    fn clamping_prevents_crossing_onto_left_secondary_monitor() {
        let m = CardMetrics::for_scale(ScalePreset::Medium);
        // Attempting to drag onto left secondary monitor (X = -500) must clamp to X = 0
        let (x, y) = clamp_window_pos(PRIMARY_1080P, m.window_w, m.window_h, -500, -40);
        assert_eq!((x, y), (0, 0));

        // Huge margins or monitor shrinkage never escape Primary Monitor bounds
        let (cx, cy) = compute_window_pos(PRIMARY_1080P, m, 5000, 5000);
        assert_eq!(cx, 0);
        assert_eq!(cy, 1080 - m.window_h);
    }

    #[test]
    fn drag_to_margins_round_trips_for_all_scales() {
        for preset in [ScalePreset::Small, ScalePreset::Medium, ScalePreset::Large] {
            let m = CardMetrics::for_scale(preset);
            let (x, y) = compute_window_pos(PRIMARY_1080P, m, 36, 28);
            let (mr, mt) = window_pos_to_margins(PRIMARY_1080P, m, x, y);
            assert_eq!((mr, mt), (36, 28));
        }
    }
}
```

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test --lib layout`
Expected: FAIL.

- [ ] **Step 3: Implement `src/layout.rs` and export in `src/lib.rs`**

Implement `Rect`, `CardMetrics::for_scale`, `clamp_window_pos`, `compute_window_pos`, and `window_pos_to_margins`.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test --lib layout`
Expected: PASS (`4 passed; 0 failed`).

- [ ] **Step 5: Commit**

```powershell
git add src/lib.rs src/layout.rs
git commit -m "feat: add primary-monitor layout metrics and strict clamping"
```

---

### Task 3: Album Art Letterbox Cropper & Adaptive Accent Extraction (`src/artwork.rs`)

**Files:**
- Create: `src/artwork.rs`
- Modify: `src/lib.rs` (add `pub mod artwork;`)

**Interfaces:**
- Consumes: `crate::config::Rgb`
- Produces:
  - `pub const DEFAULT_ADAPTIVE_ACCENT: Rgb = Rgb { r: 138, g: 164, b: 255 };` (icy blue-violet fallback)
  - `pub struct RgbaImage { pub width: u32, pub height: u32, pub pixels: Vec<u8> }` (`RGBA8`, `len == width * height * 4`)
  - `pub fn hash_bytes(bytes: &[u8]) -> u64` (64-bit FNV-1a for thumbnail deduplication)
  - `pub fn crop_letterbox(img: &RgbaImage) -> RgbaImage` — inspects symmetric border thickness (both uniform 4-side frame like Spotify's 33 px on 300×300 and top/bottom or left/right letterbox pairs) where edge rows/columns have low brightness (`max_channel <= 14`) and low variance; enforces safety guardrails: max crop per side `<= 18%` of dimension, remaining dimension `>= 64%` of original, and never crops an already uniformly dark/black image into nothing.
  - `pub fn extract_accent_color(img: &RgbaImage) -> Rgb` — samples pixels across the cropped image, ignores near-black (`luma < 28`), near-white (`luma > 235`), and near-gray (`saturation < 0.16`) pixels, picks the dominant hue bucket weighted by saturation, clamps output HSL saturation into `[0.48, 0.85]` and lightness into `[0.54, 0.72]` so the rim glow and progress bar always stay readable on dark glass; returns `DEFAULT_ADAPTIVE_ACCENT` if no chromatic pixels exist.

- [ ] **Step 1: Write failing artwork tests in `src/artwork.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn solid_img(w: u32, h: u32, r: u8, g: u8, b: u8) -> RgbaImage {
        let mut pixels = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..(w * h) {
            pixels.extend_from_slice(&[r, g, b, 255]);
        }
        RgbaImage { width: w, height: h, pixels }
    }

    #[test]
    fn strips_spotify_33px_black_border_on_300x300_cover() {
        let mut img = solid_img(300, 300, 2, 2, 2);
        for y in 33..267 {
            for x in 33..267 {
                let i = ((y * 300 + x) * 4) as usize;
                img.pixels[i..i + 4].copy_from_slice(&[210, 80, 45, 255]);
            }
        }
        let cropped = crop_letterbox(&img);
        assert_eq!((cropped.width, cropped.height), (234, 234));
        assert_eq!(&cropped.pixels[0..3], &[210, 80, 45]);
    }

    #[test]
    fn preserves_legitimately_all_black_or_dark_cover_art() {
        let dark = solid_img(300, 300, 5, 5, 6);
        let cropped = crop_letterbox(&dark);
        assert_eq!((cropped.width, cropped.height), (300, 300));
    }

    #[test]
    fn extracts_readable_vibrant_accent_and_falls_back_on_grayscale() {
        let red_cover = solid_img(64, 64, 180, 20, 30);
        let accent = extract_accent_color(&red_cover);
        assert!(accent.r > accent.g && accent.r > accent.b);
        // Must be bright enough to read cleanly on dark obsidian glass
        assert!(accent.r >= 160);

        let gray_cover = solid_img(64, 64, 90, 90, 90);
        assert_eq!(extract_accent_color(&gray_cover), DEFAULT_ADAPTIVE_ACCENT);
    }

    #[test]
    fn hash_bytes_is_deterministic_and_distinguishes_inputs() {
        assert_eq!(hash_bytes(b"cover-a"), hash_bytes(b"cover-a"));
        assert_ne!(hash_bytes(b"cover-a"), hash_bytes(b"cover-b"));
    }
}
```

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test --lib artwork`
Expected: FAIL.

- [ ] **Step 3: Implement `src/artwork.rs` and export in `src/lib.rs`**

Implement `RgbaImage`, `hash_bytes`, `crop_letterbox` (scanning inward from each edge while `> 96%` of pixels on the row/col are near-black `<= 14`, pairing opposite edges symmetrically via `min(left, right)` / `min(top, bottom)`, refusing crop if remaining area `< 64%` or edge `> 18%` or image is uniform black), and `extract_accent_color` (12-bin hue histogram weighted by chroma + HSL lightness/saturation clamping).

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test --lib artwork`
Expected: PASS (`4 passed; 0 failed`).

- [ ] **Step 5: Commit**

```powershell
git add src/lib.rs src/artwork.rs
git commit -m "feat: add Spotify letterbox cropper and adaptive accent extraction"
```

---

### Task 4: Media Session Selection & Timeline Extrapolation (`src/media.rs`)

**Files:**
- Create: `src/media.rs`
- Modify: `src/lib.rs` (add `pub mod media;`)

**Interfaces:**
- Consumes: `crate::config::{Rgb, SourceFilter}`, `crate::artwork::RgbaImage`
- Produces:
  - `pub enum PlaybackStatus { Playing, Paused, Stopped }`
  - `pub struct MediaTimeline { pub start_ms: u64, pub position_ms: u64, pub end_ms: u64, pub last_updated_unix_ms: i64, pub playback_rate: f64 }` (derives `Clone, Copy, Debug, Default, PartialEq`)
  - `pub struct RawSession { pub app_id: String, pub is_current: bool, pub status: PlaybackStatus, pub title: String, pub artist: String, pub album: String, pub timeline: MediaTimeline, pub updated_order: u64 }`
  - `pub struct MediaSnapshot { pub app_id: String, pub status: PlaybackStatus, pub title: String, pub artist: String, pub album: String, pub timeline: MediaTimeline, pub cover: Option<Arc<RgbaImage>>, pub cover_hash: u64, pub accent: Rgb }`
  - `pub fn select_best_session<'a>(sessions: &'a [RawSession], filter: SourceFilter, last_active_app: Option<&str>) -> Option<&'a RawSession>`
    - Filters by `SourceFilter` (`SpotifyOnly` matches `app_id.to_ascii_lowercase().contains("spotify")`).
    - Skips phantom sessions whose `title.trim().is_empty()` AND `status != PlaybackStatus::Playing`; if `Playing` with empty title, keeps it so UI can display `"Bilinmeyen Parça"`.
    - Priority: (1) `Playing` + `is_current`; (2) any `Playing` with highest `updated_order`; (3) `Paused` matching `last_active_app`; (4) `Paused` + `is_current`; (5) none.
  - `pub fn normalize_title(raw: &str) -> String` (trims; returns `"Bilinmeyen Parça"` if empty).
  - `pub fn extrapolate_position_ms(timeline: &MediaTimeline, status: PlaybackStatus, now_unix_ms: i64) -> Option<(u64, u64)>`
    - Returns `None` if `timeline.end_ms <= timeline.start_ms` (live stream / unknown duration).
    - Computes `duration = end_ms - start_ms`; base offset `pos = position_ms.saturating_sub(start_ms)`.
    - If `Playing`, adds `((now_unix_ms - last_updated_unix_ms).max(0) as f64 * rate.clamp(0.0, 4.0)).round() as u64`, clamped to `0..=duration`.
    - If `Paused`/`Stopped`, returns `Some((pos.min(duration), duration))` (frozen).
  - `pub fn format_timestamp_ms(ms: u64) -> String` (`"m:ss"` under 1 hour, `"h:mm:ss"` at/above 1 hour).

- [ ] **Step 1: Write failing media tests in `src/media.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn session(app: &str, current: bool, status: PlaybackStatus, title: &str, order: u64) -> RawSession {
        RawSession {
            app_id: app.into(),
            is_current: current,
            status,
            title: title.into(),
            artist: "Müslüm Gürses".into(),
            album: "Küskünüm".into(),
            timeline: MediaTimeline::default(),
            updated_order: order,
        }
    }

    #[test]
    fn playing_session_beats_paused_current_and_respects_spotify_filter() {
        let sessions = vec![
            session("chrome.exe", true, PlaybackStatus::Paused, "Video", 1),
            session("Spotify.exe", false, PlaybackStatus::Playing, "Hasret Rüzgârları", 2),
        ];
        let best = select_best_session(&sessions, SourceFilter::AllMedia, None).unwrap();
        assert_eq!(best.app_id, "Spotify.exe");

        let only_chrome = vec![session("chrome.exe", true, PlaybackStatus::Playing, "YouTube", 3)];
        assert!(select_best_session(&only_chrome, SourceFilter::SpotifyOnly, None).is_none());
    }

    #[test]
    fn skips_empty_title_phantom_paused_session_and_normalizes_playing_empty_title() {
        let sessions = vec![session("msedge.exe", true, PlaybackStatus::Paused, "   ", 1)];
        assert!(select_best_session(&sessions, SourceFilter::AllMedia, None).is_none());
        assert_eq!(normalize_title("   "), "Bilinmeyen Parça");
        assert_eq!(normalize_title("  Hasret Rüzgârları 🎵 "), "Hasret Rüzgârları 🎵");
    }

    #[test]
    fn extrapolates_playing_freezes_paused_and_handles_clock_skew_and_live_streams() {
        let tl = MediaTimeline {
            start_ms: 0,
            position_ms: 39_327,
            end_ms: 297_520,
            last_updated_unix_ms: 1_000_000,
            playback_rate: 1.0,
        };
        assert_eq!(extrapolate_position_ms(&tl, PlaybackStatus::Playing, 1_004_500), Some((43_827, 297_520)));
        assert_eq!(extrapolate_position_ms(&tl, PlaybackStatus::Paused, 1_050_000), Some((39_327, 297_520)));
        // Future last_updated_unix_ms (clock skew) must not underflow
        assert_eq!(extrapolate_position_ms(&tl, PlaybackStatus::Playing, 990_000), Some((39_327, 297_520)));
        // Clamps to end_ms
        assert_eq!(extrapolate_position_ms(&tl, PlaybackStatus::Playing, 2_000_000), Some((297_520, 297_520)));
        // Zero duration live stream returns None
        let live = MediaTimeline { start_ms: 0, position_ms: 1000, end_ms: 0, last_updated_unix_ms: 1_000_000, playback_rate: 1.0 };
        assert_eq!(extrapolate_position_ms(&live, PlaybackStatus::Playing, 1_005_000), None);
    }

    #[test]
    fn formats_timestamps_cleanly() {
        assert_eq!(format_timestamp_ms(0), "0:00");
        assert_eq!(format_timestamp_ms(84_000), "1:24");
        assert_eq!(format_timestamp_ms(3_661_000), "1:01:01");
    }
}
```

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test --lib media`
Expected: FAIL.

- [ ] **Step 3: Implement `src/media.rs` and export in `src/lib.rs`**

Implement all types and pure functions listed in Interfaces.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test --lib media`
Expected: PASS (`4 passed; 0 failed`).

- [ ] **Step 5: Commit**

```powershell
git add src/lib.rs src/media.rs
git commit -m "feat: add SMTC session priority selection and timeline extrapolation"
```

---

### Task 5: Animation, Marquee & Auto-Hide State Machine (`src/state.rs`)

**Files:**
- Create: `src/state.rs`
- Modify: `src/lib.rs` (add `pub mod state;`)

**Interfaces:**
- Consumes: `crate::media::{MediaSnapshot, PlaybackStatus}`, `crate::artwork::RgbaImage`, `crate::config::Rgb`
- Produces:
  - `pub enum RedrawCadence { Idle, Slow10Hz, Active30Hz }`
  - `pub struct RenderSnapshot { pub visible: bool, pub opacity: f32, pub slide_x: f32, pub crossfade: f32, pub prev_cover: Option<Arc<RgbaImage>>, pub track_title: String, pub artist: String, pub status: PlaybackStatus, pub cover: Option<Arc<RgbaImage>>, pub accent: Rgb, pub progress: Option<(u64, u64)>, pub marquee_offset_px: f32, pub marquee_active: bool, pub eq_phase_rad: f32, pub move_mode: bool, pub is_placeholder: bool }`
  - `pub struct OverlayStateMachine`
    - `pub fn new(auto_hide_on_pause: bool) -> Self`
    - `pub fn set_auto_hide(&mut self, enabled: bool, now_ms: u64)`
    - `pub fn set_manual_hidden(&mut self, hidden: bool, now_ms: u64)`
    - `pub fn toggle_manual_hidden(&mut self, now_ms: u64) -> bool`
    - `pub fn is_manual_hidden(&self) -> bool`
    - `pub fn set_move_mode(&mut self, active: bool, now_ms: u64)`
    - `pub fn is_move_mode(&self) -> bool`
    - `pub fn set_title_overflow(&mut self, text_width_px: f32, slot_width_px: f32)`
    - `pub fn on_media_update(&mut self, snapshot: Option<MediaSnapshot>, now_ms: u64)`
    - `pub fn tick(&mut self, now_ms: u64, now_unix_ms: i64) -> RenderSnapshot`
    - `pub fn cadence(&self) -> RedrawCadence`

Exact spec timing constants pinned inside `src/state.rs`:
- Show/slide transition: `220 ms` cubic ease-out, `8.0 px` slide from right (`+8.0 -> 0.0`).
- Track/cover crossfade while visible: `180 ms`.
- Auto-hide on pause/stop/no-media: when `auto_hide_on_pause == true`, dim opacity to `0.65` for `5_000 ms`, then fade out over `300 ms` (`0.65 -> 0.0`) -> `visible = false`, `RedrawCadence::Idle`. When `auto_hide_on_pause == false`, paused tracks remain visible dimmed at `0.65` (`RedrawCadence::Idle`) until media closes (`None`), which fades out over `300 ms`.
- Marquee (when `text_width_px > slot_width_px + 1.0`): initial hold `2_000 ms`, scroll left at `32.0 px/s` over `cycle = text_width_px + 48.0`, hold `1_500 ms` at loop reset.
- Move Mode: forces `visible = true`, `opacity = 1.0`, shows preview placeholder (`"rs-music-overlay"`, `"Sürükle • Kilitlemek için Esc / Sağ Tık"`) if no media is active.
- Manual Hide: overrides playback events (`visible = false`, `Idle`) unless Move Mode is active.

- [ ] **Step 1: Write failing state machine tests in `src/state.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::artwork::DEFAULT_ADAPTIVE_ACCENT;
    use crate::media::MediaTimeline;

    fn snap(title: &str, status: PlaybackStatus) -> MediaSnapshot {
        MediaSnapshot {
            app_id: "Spotify.exe".into(),
            status,
            title: title.into(),
            artist: "Müslüm Gürses".into(),
            album: "Küskünüm".into(),
            timeline: MediaTimeline { start_ms: 0, position_ms: 10_000, end_ms: 100_000, last_updated_unix_ms: 1_000, playback_rate: 1.0 },
            cover: None,
            cover_hash: 0,
            accent: DEFAULT_ADAPTIVE_ACCENT,
        }
    }

    #[test]
    fn show_transition_slides_in_and_settles_to_10hz() {
        let mut sm = OverlayStateMachine::new(true);
        assert_eq!(sm.cadence(), RedrawCadence::Idle);
        sm.on_media_update(Some(snap("Hasret Rüzgârları", PlaybackStatus::Playing)), 1000);
        let mid = sm.tick(1110, 1110);
        assert!(mid.visible && mid.opacity > 0.0 && mid.opacity < 1.0 && mid.slide_x > 0.0);
        assert_eq!(sm.cadence(), RedrawCadence::Active30Hz);
        let done = sm.tick(1300, 1300);
        assert!((done.opacity - 1.0).abs() < 1e-4 && done.slide_x.abs() < 1e-4);
        assert_eq!(sm.cadence(), RedrawCadence::Slow10Hz);
    }

    #[test]
    fn pause_dims_for_5s_then_fades_out_in_300ms_and_idles() {
        let mut sm = OverlayStateMachine::new(true);
        sm.on_media_update(Some(snap("Şarkı", PlaybackStatus::Playing)), 0);
        let _ = sm.tick(500, 500);
        sm.on_media_update(Some(snap("Şarkı", PlaybackStatus::Paused)), 1000);
        let dimmed = sm.tick(3000, 3000);
        assert!(dimmed.visible && (dimmed.opacity - 0.65).abs() < 0.05);
        let fading = sm.tick(6150, 6150);
        assert!(fading.visible && fading.opacity < 0.65 && fading.opacity > 0.0);
        let hidden = sm.tick(6400, 6400);
        assert!(!hidden.visible && hidden.opacity == 0.0);
        assert_eq!(sm.cadence(), RedrawCadence::Idle);
    }

    #[test]
    fn manual_hide_overrides_playback_and_move_mode_forces_preview() {
        let mut sm = OverlayStateMachine::new(true);
        sm.on_media_update(Some(snap("Şarkı", PlaybackStatus::Playing)), 0);
        sm.set_manual_hidden(true, 100);
        assert!(!sm.tick(200, 200).visible);
        assert_eq!(sm.cadence(), RedrawCadence::Idle);

        sm.on_media_update(None, 300);
        sm.set_move_mode(true, 400);
        let frame = sm.tick(450, 450);
        assert!(frame.visible && frame.move_mode && frame.is_placeholder);
    }

    #[test]
    fn marquee_holds_2s_scrolls_at_32px_per_sec_and_activates_30hz() {
        let mut sm = OverlayStateMachine::new(true);
        sm.on_media_update(Some(snap("Çok Uzun Bir Şarkı İsmi Testi", PlaybackStatus::Playing)), 0);
        let _ = sm.tick(300, 300);
        sm.set_title_overflow(320.0, 228.0);
        assert_eq!(sm.tick(1500, 1500).marquee_offset_px, 0.0);
        let scrolled = sm.tick(3300, 3300);
        assert!(scrolled.marquee_active && scrolled.marquee_offset_px > 20.0);
        assert_eq!(sm.cadence(), RedrawCadence::Active30Hz);
    }
}
```

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test --lib state`
Expected: FAIL.

- [ ] **Step 3: Implement `src/state.rs` and export in `src/lib.rs`**

Implement `OverlayStateMachine`, cubic ease-out helper, pause auto-hide timer, track crossfade, marquee loop, and `RedrawCadence` selector.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test --lib state`
Expected: PASS (`4 passed; 0 failed`).

- [ ] **Step 5: Commit**

```powershell
git add src/lib.rs src/state.rs
git commit -m "feat: add overlay animation, marquee, and auto-hide state machine"
```

---

### Task 6: Background COM MTA Windows SMTC Worker (`src/smtc.rs`)

**Files:**
- Create: `src/smtc.rs`
- Modify: `src/lib.rs` (add `pub mod smtc;`)

**Interfaces:**
- Consumes: `crate::config::SourceFilter`, `crate::artwork::{RgbaImage, crop_letterbox, extract_accent_color, hash_bytes, DEFAULT_ADAPTIVE_ACCENT}`, `crate::media::{MediaSnapshot, MediaTimeline, PlaybackStatus, RawSession, normalize_title, select_best_session}`
- Produces:
  - `pub const WM_APP_MEDIA_UPDATE: u32 = 0x8000 + 1;` (`WM_APP + 1`)
  - `pub enum SmtcCommand { SetFilter(SourceFilter), ForceRefresh, Shutdown }`
  - `pub struct SmtcWorker { ... }` (implements `Drop` to send `Shutdown` and join cleanly)
    - `pub fn spawn(notify_hwnd: isize, initial_filter: SourceFilter) -> (Self, std::sync::mpsc::Receiver<Option<MediaSnapshot>>)`
    - `pub fn set_filter(&self, filter: SourceFilter)`
    - `pub fn force_refresh(&self)`
  - `pub fn decode_image_bytes_wic(bytes: &[u8]) -> Option<RgbaImage>` — uses `IWICImagingFactory` + `IWICStream::InitializeFromMemory` + `CreateDecoderFromStream` + `IWICFormatConverter` (`GUID_WICPixelFormat32bppRGBA`), returning `None` cleanly on corrupt/empty bytes.

Key implementation rules:
- Worker thread initializes COM with `CoInitializeEx(None, COINIT_MULTITHREADED)` (RAII `ComGuard` calling `CoUninitialize` on drop).
- Requests `GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.join()?`.
- Subscribes to `SessionsChanged` and `CurrentSessionChanged`, plus per-session `MediaPropertiesChanged`, `PlaybackInfoChanged`, `TimelinePropertiesChanged` (all setting a shared `AtomicBool` / `Condvar` dirty signal so callbacks return immediately without blocking WinRT threads).
- Runs a 2-second reconciliation fallback timeout on the `Condvar`.
- Deduplicates thumbnail work by caching `(app_id, title, artist, album, thumbnail_hash)` and keeping the previous decoded `Arc<RgbaImage>` + accent color; if `OpenReadAsync` or WIC decoding fails (e.g., closed browser tab), logs/ignores non-fatally and emits `cover: None, accent: DEFAULT_ADAPTIVE_ACCENT`.
- After sending `Option<MediaSnapshot>` through `mpsc::Sender`, calls `PostMessageW(HWND(notify_hwnd as *mut _), WM_APP_MEDIA_UPDATE, WPARAM(0), LPARAM(0))` when `notify_hwnd != 0`.

- [ ] **Step 1: Write failing WIC decoder & SMTC worker smoke tests in `src/smtc.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wic_decoder_rejects_corrupt_bytes_and_decodes_valid_bmp() {
        // Initialize MTA COM for test thread
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
        assert!(decode_image_bytes_wic(b"not an image").is_none());
        assert!(decode_image_bytes_wic(&[]).is_none());

        // Minimal valid 1x1 24-bit BMP (BGR = 10, 20, 200 -> RGB = 200, 20, 10)
        let bmp: [u8; 58] = [
            0x42, 0x4D, 58, 0, 0, 0, 0, 0, 0, 0, 54, 0, 0, 0,
            40, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 24, 0,
            0, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0, 0, 0, 10, 20, 200, 0,
        ];
        let decoded = decode_image_bytes_wic(&bmp).expect("valid 1x1 BMP must decode");
        assert_eq!((decoded.width, decoded.height), (1, 1));
        assert_eq!(&decoded.pixels, &[200, 20, 10, 255]);
    }

    #[test]
    fn smtc_worker_spawns_and_shuts_down_cleanly() {
        let (worker, rx) = SmtcWorker::spawn(0, SourceFilter::AllMedia);
        worker.force_refresh();
        let _ = rx.recv_timeout(std::time::Duration::from_secs(3));
        drop(worker);
    }
}
```

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test --lib smtc`
Expected: FAIL.

- [ ] **Step 3: Implement `src/smtc.rs` and export in `src/lib.rs`**

Implement `decode_image_bytes_wic`, COM MTA worker loop, WinRT SMTC event registration & snapshot capture, thumbnail deduplication cache, and graceful `Drop` join.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test --lib smtc`
Expected: PASS (`2 passed; 0 failed`).

- [ ] **Step 5: Commit**

```powershell
git add src/lib.rs src/smtc.rs
git commit -m "feat: add COM MTA Windows SMTC worker and WIC thumbnail decoder"
```

---

### Task 7: Software Direct2D + DirectWrite + `UpdateLayeredWindow` Renderer (`src/render.rs`)

**Files:**
- Create: `src/render.rs`
- Modify: `src/lib.rs` (add `pub mod render;`)

**Interfaces:**
- Consumes: `crate::config::{Rgb, ScalePreset, ThemeMode}`, `crate::layout::CardMetrics`, `crate::state::RenderSnapshot`, `crate::media::{PlaybackStatus, format_timestamp_ms}`, `crate::artwork::RgbaImage`
- Produces:
  - `pub struct FrameMeasure { pub title_width_px: f32, pub slot_width_px: f32 }`
  - `pub struct LayeredRenderer { ... }` (RAII `Drop` releases GDI `HBITMAP`/`HDC` and COM interfaces cleanly)
    - `pub fn new(scale: ScalePreset) -> windows::core::Result<Self>`
    - `pub fn resize(&mut self, scale: ScalePreset) -> windows::core::Result<()>`
    - `pub fn metrics(&self) -> CardMetrics`
    - `pub fn render_to_buffer(&mut self, frame: &RenderSnapshot, theme: ThemeMode) -> windows::core::Result<FrameMeasure>` — draws onto internal `IWICBitmap (GUID_WICPixelFormat32bppPBGRA)` via `D2D1_RENDER_TARGET_TYPE_SOFTWARE` + DirectWrite (`Segoe UI Variable Display`/`Text` with fallback `Segoe UI`, `D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT`), then copies into reusable top-down `CreateDIBSection`.
    - `pub fn present(&self, hwnd: HWND, x: i32, y: i32) -> windows::core::Result<()>` — calls `UpdateLayeredWindow(hwnd, ..., ULW_ALPHA)` with `AC_SRC_ALPHA`, `SourceConstantAlpha = 255`.
    - `pub fn pixels_bgra(&self) -> &[u8]` — exposes the top-down premultiplied BGRA slice for pixel-level unit tests.

Visual details pinned by spec:
- Soft multi-layer outer drop shadow inside the `10 px` transparent pad.
- Obsidian glass card `rgba(14, 16, 22, 0.84)` with `16 px` radius, subtle top vertical highlight gradient, and `1 px` accent-tinted inner rim (`Adaptive` dominant RGB, `DarkGlass` `#E2E8F0`, `Sunset` linear gradient `#FFB25B -> #C079F2`).
- Rounded-square (`10 px` radius) `56 × 56` album cover uploaded/cached by `Arc::as_ptr` identity into `ID2D1Bitmap` (with bilinear/high-quality scaling + subtle `1 px` inner border, crossfading from `prev_cover` using `frame.crossfade`), or procedural music-note vector emblem when `cover.is_none()`.
- Title line (`14.5 px` SemiBold `#F6F8FC`): single-line clipped to `text_w`; when `marquee_active`, draws twice separated by `48 px * scale` shifted by `-marquee_offset_px` with soft left/right opacity mask.
- Artist line (`12 px` Regular `#B8C0D2`) truncated with DirectWrite `DWRITE_TRIMMING_GRANULARITY_CHARACTER` ellipsis; right-aligned animated 3-bar equalizer (`Playing`) or pause bars (`Paused`).
- Progress bar (`3 px` height, rounded, `rgba(255,255,255,0.14)` track + accent fill) + `10 px` tabular timestamps (`#8C96AD`); when `frame.progress.is_none()`, omit progress row and vertically center Title + Artist.
- Move Mode: draws a crisp cyan (`#38BDF8`) dashed outline (`2 px`) around the card.

- [ ] **Step 1: Write failing offscreen renderer tests in `src/render.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::artwork::DEFAULT_ADAPTIVE_ACCENT;

    fn sample_frame(move_mode: bool) -> RenderSnapshot {
        RenderSnapshot {
            visible: true,
            opacity: 1.0,
            slide_x: 0.0,
            crossfade: 1.0,
            prev_cover: None,
            track_title: "Hasret Rüzgârları — İğne Çiçek 🎵".into(),
            artist: "Müslüm Gürses".into(),
            status: PlaybackStatus::Playing,
            cover: None,
            accent: DEFAULT_ADAPTIVE_ACCENT,
            progress: Some((84_000, 297_520)),
            marquee_offset_px: 0.0,
            marquee_active: false,
            eq_phase_rad: 1.2,
            move_mode,
            is_placeholder: false,
        }
    }

    #[test]
    fn renders_non_empty_premultiplied_glass_card_with_transparent_corners() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let mut r = LayeredRenderer::new(ScalePreset::Medium).unwrap();
        let measure = r.render_to_buffer(&sample_frame(false), ThemeMode::Adaptive).unwrap();
        assert!(measure.title_width_px > 50.0);
        let px = r.pixels_bgra();
        // Top-left outer corner pixel (0,0) must remain fully transparent
        assert_eq!(px[3], 0);
        // Center of card must have non-zero alpha
        let w = r.metrics().window_w as usize;
        let center_alpha = px[(48 * w + 170) * 4 + 3];
        assert!(center_alpha >= 180);
    }

    #[test]
    fn renders_all_themes_scales_and_move_mode_without_error() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let mut r = LayeredRenderer::new(ScalePreset::Small).unwrap();
        for scale in [ScalePreset::Small, ScalePreset::Medium, ScalePreset::Large] {
            r.resize(scale).unwrap();
            for theme in [ThemeMode::Adaptive, ThemeMode::DarkGlass, ThemeMode::Sunset] {
                let mut f = sample_frame(true);
                f.progress = None; // live stream vertical centering path
                r.render_to_buffer(&f, theme).unwrap();
            }
        }
    }
}
```

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test --lib render`
Expected: FAIL.

- [ ] **Step 3: Implement `src/render.rs` and export in `src/lib.rs`**

Implement `LayeredRenderer` (WIC factory, software Direct2D factory, DirectWrite factory, reusable `IWICBitmap` + `ID2D1RenderTarget` + top-down `CreateDIBSection`, cached album art `ID2D1Bitmap`, full Glass Pill drawing, and `present`).

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test --lib render`
Expected: PASS (`2 passed; 0 failed`).

- [ ] **Step 5: Commit**

```powershell
git add src/lib.rs src/render.rs
git commit -m "feat: add software Direct2D/DirectWrite/WIC layered overlay renderer"
```

---

### Task 8: System Tray, Hotkeys, Click-Through Window & Live Host Verification (`src/tray.rs`, `src/main.rs`)

**Files:**
- Create: `src/tray.rs`
- Create: `src/main.rs`
- Modify: `src/lib.rs` (add `pub mod tray;`)

**Interfaces:**
- `src/tray.rs`:
  - Consumes: `crate::config::{OverlayConfig, ScalePreset, SourceFilter, ThemeMode}`
  - Produces:
    - `pub const WM_TRAYICON: u32 = 0x8000 + 2;`
    - Command IDs (`CMD_TOGGLE_VIS`, `CMD_TOGGLE_MOVE`, `CMD_RESET_POS`, `CMD_AUTO_HIDE`, `CMD_SRC_ALL`, `CMD_SRC_SPOTIFY`, `CMD_THEME_ADAPTIVE`, `CMD_THEME_DARK`, `CMD_THEME_SUNSET`, `CMD_SCALE_SMALL`, `CMD_SCALE_MEDIUM`, `CMD_SCALE_LARGE`, `CMD_EXIT`)
    - `pub struct TrayIcon { ... }` (RAII `Drop` calls `Shell_NotifyIconW(NIM_DELETE)` and `DestroyIcon`)
      - `pub fn create(hwnd: HWND) -> windows::core::Result<Self>` (generates procedural 32×32 ARGB music-badge `HICON` via `CreateIconIndirect`)
      - `pub fn set_tooltip(&self, text: &str)` (safely truncates UTF-16 to `<= 127` code units + NUL)
      - `pub fn show_context_menu(&self, hwnd: HWND, cfg: &OverlayConfig, manual_hidden: bool, move_mode: bool)` (Turkish labels matching spec verbatim, calls `SetForegroundWindow(hwnd)` only while menu opens per Win32 `TrackPopupMenu` requirement, posts `WM_NULL` after)
- `src/main.rs`:
  - Consumes: all modules from `rs_music_overlay`
  - Single-instance named mutex `Local\DenizRsMusicOverlaySingleInstance` (exits cleanly with `0` if `ERROR_ALREADY_EXISTS`).
  - `SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)` + STA `CoInitializeEx(COINIT_APARTMENTTHREADED)`.
  - Creates click-through topmost layered window (`WS_POPUP`, `WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`), initially hidden (`SW_HIDE`) until media arrives or Move Mode opens; never steals focus (`SW_SHOWNOACTIVATE`).
  - Registers global hotkeys `Ctrl+Alt+M` (`HOTKEY_TOGGLE = 1`) and `Ctrl+Alt+L` (`HOTKEY_MOVE = 2`) non-fatally (continues cleanly if already claimed by another app).
  - Tray interactions: `WM_TRAYICON` left double-click (`WM_LBUTTONDBLCLK`) toggles manual visibility override; right-click (`WM_RBUTTONUP`) opens the Turkish popup menu.
  - Move Mode: strips `WS_EX_TRANSPARENT`, captures left-button drag clamped strictly to `primary_monitor_rect()`, locks back on `Ctrl+Alt+L`, `Esc`, right-click on overlay, or tray `Kilitle`, and atomically saves `MusicOverlayConfig.json`.
  - Topmost watchdog (`TIMER_TOPMOST = 2`, 2000 ms while visible): calls `SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)`.
  - Adaptive render timer (`TIMER_RENDER = 1`): stopped (`KillTimer`) on `RedrawCadence::Idle`, `100 ms` on `Slow10Hz`, `33 ms` on `Active30Hz`.
  - Handles `WM_DISPLAYCHANGE` and `WM_DPICHANGED` by re-querying Primary Monitor via `MonitorFromPoint(POINT{x:0,y:0}, MONITOR_DEFAULTTOPRIMARY)` + `GetMonitorInfoW` and re-clamping position.

- [ ] **Step 1: Write failing tray helper tests in `src/tray.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procedural_tray_icon_creates_and_destroys_cleanly() {
        let icon = create_procedural_icon().expect("procedural HICON creation must succeed");
        assert!(!icon.is_invalid());
        unsafe { let _ = windows::Win32::UI::WindowsAndMessaging::DestroyIcon(icon); }
    }

    #[test]
    fn tooltip_encoding_truncates_safely_within_128_u16_with_turkish_and_emoji() {
        let long = format!("rs-music-overlay — {} 🎵", "ŞarkıĞüöçİ".repeat(20));
        let buf = encode_tooltip_128(&long);
        assert_eq!(buf.len(), 128);
        assert_eq!(buf[127], 0);
        // Must not split a UTF-16 surrogate pair before the terminating NUL
        let nul_pos = buf.iter().position(|&c| c == 0).unwrap();
        assert!(String::from_utf16(&buf[..nul_pos]).is_ok());
    }
}
```

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test --lib tray`
Expected: FAIL.

- [ ] **Step 3: Implement `src/tray.rs`, export in `src/lib.rs`, and implement `src/main.rs`**

Implement procedural icon, `TrayIcon` RAII menu/tooltip in `src/tray.rs`, and the full Win32 application runtime in `src/main.rs`.

- [ ] **Step 4: Run full test suite, clippy, and release build**

Run:
```powershell
cargo test
cargo clippy --all-targets -- -D warnings
cargo build --release
```
Expected: All tests PASS, zero clippy warnings, `target/release/rs-music-overlay.exe` produced cleanly.

- [ ] **Step 5: Live host smoke verification**

Launch `target/release/rs-music-overlay.exe` briefly on Deniz's host while Spotify is active, verify via PowerShell Win32 inspection that:
1. Exactly one `rs-music-overlay` process runs (launching a second instance exits immediately with code `0`).
2. The overlay `HWND` has `WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`.
3. The window `RECT` is strictly inside `0..1920, 0..1080` at the top-right corner (`x = 1570, y = 10` at Medium 1.0x).
4. Clean shutdown leaves zero orphan process or tray handle.

- [ ] **Step 6: Commit**

```powershell
git add src/lib.rs src/tray.rs src/main.rs
git commit -m "feat: add system tray, global hotkeys, and click-through overlay runtime"
```
