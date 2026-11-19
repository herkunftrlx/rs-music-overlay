# Design Document — `rs-music-overlay` (Untouchable Now-Playing HUD)

**Date:** 2026-11-20  
**Author:** Antigravity (for Deniz)  
**Review Status:** Builder check passed — Approved by Deniz on 2026-11-20  
**Project Size:** Standalone desktop utility project  
**Repo Path:** `C:\Users\denizrl_\.gemini\antigravity\scratch\rs-music-overlay`

---

## 1. Intent & Why

Deniz wants a compact, live "Now Playing" music HUD pinned to the **top-right corner** of the screen that is completely **untouchable** (*click-through* and *non-focus-stealing*).

Two specific frustrations motivate it:
1. **Gaming safety:** Normal desktop mini-players absorb accidental clicks, steal window focus, or disrupt aim mid-match (e.g., Rocket League). Windows' built-in volume/media flyout disappears after a couple of seconds.
2. **Screen recording clarity:** When saving clips via NVIDIA App Instant Replay (15 s clips, 1080p 60 FPS AV1), having a clean, permanent-while-playing song card in the top-right corner automatically attributes the background music without colliding with Rocket League's own bottom-right music toast.

---

## 2. Goals, Non-Goals, and Anti-Goals

### Goals
- Always-on-top, **100% click-through** and **never-focus-stealing** overlay in the top-right corner of the primary monitor.
- Displays live actively playing media (track title, artist, album art, playback state, progress) locally with **zero API keys or OAuth login** via Windows SMTC (`GlobalSystemMediaTransportControls`).
- Shows up reliably in **NVIDIA App** Instant Replay / Record with **Desktop Capture ON** over **Borderless Windowed** games.
- Single, ultra-lightweight **portable `.exe`** written in idiomatic Rust (`edition = "2024"`) with zero external runtime dependencies, zero game injection (anti-cheat safe), and near-zero idle CPU / zero GPU queue overhead.
- Clean escape hatch (system tray + global hotkeys + temporary Move Mode) so an untouchable window never traps the user.

### Non-Goals
- **No media playback controls on the overlay itself** (no clickable play/pause/skip buttons — the overlay must remain completely untouchable during normal use).
- **No DirectX/Vulkan DLL injection or game process hooking** (unnecessary with Borderless + Desktop Capture, and unsafe for anti-cheat).
- **No synced lyrics, audio spectrum visualizer, or Spotify Web API OAuth integration** in v1 (can be revisited later if requested).
- **No installer, Windows service, or automatic registry startup modification by default** (portable ZIP / standalone `.exe` philosophy).

### Anti-Goals (Failure even if it technically runs)
- Stealing window focus or eating even a single mouse click/hover while playing Rocket League or using desktop apps.
- Causing DWM to drop the primary monitor from **144 Hz to 60 Hz** by overlapping or spanning onto the secondary monitor (`\\.\DISPLAY2`).
- Rendering garbled Turkish characters (`ğ, ş, ı, İ, ö, ü, ç, â`) or ugly black letterboxing frames around Spotify SMTC album art.
- Consuming noticeable CPU/GPU while static/paused, or leaking GDI/COM/WIC handles over multi-hour gaming sessions.
- Appearing in Alt+Tab or taskbar, or leaving the user with no way to reposition, hide, or quit it.

---

## 3. Verified Target Environment & Constraints

Directly inspected on Deniz's host on 2026-11-20:
- **OS:** Microsoft Windows 11 Home 26H2 (`10.0.26300`, Build `26300`).
- **Displays:**
  - Primary `\\.\DISPLAY1`: `1920 × 1080`, `144 Hz`, `96 DPI` (100% scaling), `WorkingArea = 1920 × 1048`.
  - Secondary `\\.\DISPLAY2`: `1440 × 900` positioned to the **left** (`X = -1440, Y = 54`).
  - **Hard constraint:** The overlay window MUST stay strictly inside the Primary Monitor bounds (`0..1920, 0..1080`) so DWM never downclocks to the secondary monitor's refresh rate (lesson directly confirmed from Deniz's `snow-overlay`).
- **GPU & DWM:**
  - `NVIDIA GeForce RTX 4050 Laptop GPU` (plus integrated AMD Radeon Graphics).
  - `HKLM\SOFTWARE\Microsoft\Windows\Dwm\OverlayTestMode = 5` (MPO already disabled — translucent layered windows won't trigger Windows 11 MPO flicker).
  - `HwSchMode = 2` (HAGS enabled), `VRROptimizeEnable = 1`.
- **Gaming & Capture:**
  - Rocket League runs in **Sınırsız (Borderless Windowed)** at `1920 × 1080`, capped at `240 FPS`, with its own native music popup in the **bottom-right**.
  - **NVIDIA App** Instant Replay (`15 s`, `1080p 60 FPS`, `AV1`, `12 Mbps`) with **Masaüstü yakalama (Desktop Capture) = ON**.
- **Music Environment:**
  - Desktop Spotify (`%APPDATA%\Spotify\Spotify.exe`) installed and actively emitting Windows SMTC (`SourceAppUserModelId = "Spotify.exe"`), including `Title`, `Artist`, `AlbumTitle`, `Thumbnail`, `Position`, `EndTime`, and `LastUpdatedTime` (updates every few seconds, requiring client-side extrapolation between updates).
  - `Spicetify` is also installed (not required for SMTC, unaffected).
- **Toolchain & Standards:**
  - `rustc 1.99.1`, `cargo 1.99.1`, `git 2.45.1` installed; no `node`/`npm`, no `.NET SDK`.
  - Pure idiomatic Rust (`edition = "2024"`), no C/C++, portable config stored alongside the `.exe`.

---

## 4. Approaches Considered & Selected

### Dropped Upfront
- **Python:** CPython runtime + GIL + WinRT/GUI wrappers consume excessive memory/GC cycles alongside 240 FPS gameplay, and single-file bundling (PyInstaller) creates large binaries prone to AV/anti-cheat heuristics.
- **WebView2 / Electron / Tauri:** Spawning Chromium/WebView2 subprocesses for a single 320×76 HUD card wastes memory and violates the lightweight portable-utility goal.

### Evaluated Approaches
1. **Pure Rust + `windows` crate (`0.62.x`) + `UpdateLayeredWindow` *(Picked by Deniz)***
   - *How:* Event-driven WinRT SMTC on a background MTA thread; per-pixel premultiplied ARGB rendering into a CPU-software `IWICBitmap` via Direct2D (`D2D1_RENDER_TARGET_TYPE_SOFTWARE`) + DirectWrite + WIC, copied into a reusable top-down `CreateDIBSection` and presented with `UpdateLayeredWindow(ULW_ALPHA, AC_SRC_ALPHA)`.
   - *Tradeoffs:* Zero GC, zero GPU pipeline contention with Rocket League, zero DirectComposition swapchain quirks with NVIDIA Desktop Capture, native Turkish/Emoji DirectWrite typography & WIC image decoding with no heavy third-party font/image crates, tiny portable single `.exe`. Slightly more manual layout code than XAML/CSS, fully manageable for a single card.
2. **Pure Rust + GPU `Direct2D` / `DirectComposition`**
   - *Tradeoffs:* Hardware-accelerated animations, but `DirectComposition` swapchain lifetime + `WS_EX_TRANSPARENT` + NVIDIA Desktop Capture adds complexity and touches the GPU queue unnecessarily for a small status card.
3. **C# (.NET WPF) + Native WinRT**
   - *Tradeoffs:* Fast XAML styling and first-class WinRT calls, but `.NET SDK` is not installed on the machine, CLR/GC/WPF adds runtime memory overhead, and self-contained portable `.exe` output is large.

---

## 5. Product & UX Specification

### Decided by Deniz
- Top-right screen position (away from Rocket League's bottom-right popup).
- Untouchable (*click-through*, non-focus-stealing, never sabotages active game or app).
- Shows actively playing music live and appears cleanly in NVIDIA Desktop Capture clips.
- Implemented via Approach 1 (Pure Rust + `windows` crate + `UpdateLayeredWindow`).

### Approved Design Calls

#### 5.1 Visual Card Design ("Broadcast-Ready Glass Pill")
- **Dimensions (Medium = `1.0x` scale):**
  - Visual card: **320 × 76 px**, rounded corners (`16 px` radius).
  - Layered window buffer includes `10 px` transparent padding on all sides for soft outer drop shadow -> **340 × 96 px** window bitmap.
  - Scale presets via tray menu: **Small (`0.85x`)**, **Medium (`1.0x`, default)**, **Large (`1.2x`)**.
  - Default anchor: Top-right of primary monitor (`\\.\DISPLAY1`), **20 px** visual inset from top and right edges.
- **Surface & Legibility (tuned for 1080p 12 Mbps AV1 over both bright skies and dark menus):**
  - Dark obsidian translucent glass fill (`rgba(14, 16, 22, 0.84)`), subtle vertical top-highlight sheen, soft outer drop shadow, and a `1 px` crisp inner border tinted by the active theme's accent color.
- **Layout Inside the Card:**
  - **Left:** `56 × 56 px` album cover art, `10 px` inset from card left/top/bottom, clipped to a `10 px` rounded square with a subtle `1 px` inner hairline border.
    - *Spotify SMTC border fix:* Automatically detects and crops uniform dark/black letterbox borders (e.g., Spotify's 33 px padding on 300×300 thumbnails) using symmetric edge inspection so dark album covers aren't mis-cropped, then high-quality scales (`WICBitmapInterpolationModeFant` / Direct2D high-quality cubic) to 56×56.
    - *No-thumbnail fallback:* Draws a clean minimalist vinyl/music-note emblem tinted with the active accent color.
  - **Right text stack** (starts `78 px` from card left, `14 px` right padding -> `228 px` text width at `1.0x`):
    - **Line 1 — Track Title:** `Segoe UI Variable Display` (fallback `Segoe UI`), SemiBold, `14.5 px`, `#F6F8FC`, `D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT` enabled for emoji + full Turkish Unicode support. Single line; if text width exceeds the slot, pauses `2.0 s`, smoothly scrolls left (*marquee* at `32 px/s`) with soft left/right alpha fade masks and a `48 px` gap before looping, pauses `1.5 s` at start.
    - **Line 2 — Artist & Status:** `Segoe UI Variable Text` (fallback `Segoe UI`), Regular, `12 px`, `#B8C0D2`, single line with ellipsis if overflowing. Right-aligned mini 3-bar animated equalizer icon while `Playing`, or muted pause icon (`❚❚`) while `Paused`.
    - **Line 3 — Progress Bar & Timestamps:** Slim `3 px` rounded progress track (`rgba(255,255,255,0.14)`) with accent fill + subtle leading glow, paired with compact `10 px` tabular timestamps (`1:24` left / `4:57` right, `#8C96AD`). If `EndTime == 0` (live stream / radio / unknown duration), hide progress bar & timestamps cleanly and vertically center Title + Artist.
- **Themes:**
  - **`Adaptive` (default):** Extracts a vibrant, readable dominant accent color from the album art (ignoring near-black/near-white pixels, clamping HSL lightness/saturation into a pleasing readable band) for the 1 px rim glow, mini equalizer, and progress fill; falls back to neutral icy blue-violet when no art is present.
  - **`Dark Glass`:** Clean neutral dark obsidian with soft silver-white accent (`#E2E8F0`).
  - **`Sunset`:** Signature `#FFB25B -> #C079F2` gradient accent matching Deniz's `rs-input-overlay`.

#### 5.2 Motion, Auto-Hide & Power Discipline
- **Track Change / Show Transition:** `220 ms` cubic ease-out fade + `8 px` horizontal slide from the right when appearing; smooth `180 ms` crossfade when switching tracks/covers while already visible.
- **Auto-Hide on Pause / No Media (default ON, toggleable in tray):**
  - When playback enters `Paused` or `Stopped` (or all sessions close), the card dims subtly to `0.65` opacity for `5 seconds`, then smoothly fades out over `300 ms` and hides (`SW_HIDE`) so paused music never clutters gameplay clips.
  - The instant playback resumes (`Playing`), it slides and fades back in smoothly (`SW_SHOWNOACTIVATE`).
  - If Auto-Hide is toggled OFF by the user, paused tracks remain visible (dimmed slightly) until all media sessions close.
- **Adaptive Redraw Pacing (0% Idle CPU):**
  - **Hidden / Paused-static:** Event-driven wait (`GetMessageW` / no render timer) -> **0 redraws/sec**.
  - **Playing without marquee/transition:** **10 fps** for gentle equalizer + progress bar.
  - **Active transition or marquee scrolling:** **30 fps**.

#### 5.3 Media Source Selection & Timeline Extrapolation
- **Source Mode:**
  - **`All Media` (default):** Tracks any Windows SMTC source (Spotify Desktop, Chrome/Edge/Brave YouTube & YouTube Music, Apple Music, VLC, etc.).
  - **`Spotify Only` (tray toggle):** Filters to sessions whose `SourceAppUserModelId` contains `"spotify"` (case-insensitive).
- **Multi-Session Priority:**
  1. If any eligible session has `PlaybackStatus::Playing`, pick it (preferring SMTC's `GetCurrentSession()` if it is eligible and playing; otherwise the first/most-recently-updated playing session).
  2. Else if an eligible session was just playing (now `Paused`), keep it for the pause/auto-hide grace period.
  3. Else treat as `NoMedia`.
- **Timeline Extrapolation:**
  - While `Playing`, compute `effective_pos = clamp(position + (now_utc - last_updated_time) * playback_rate, start_time, end_time)`. Freeze at `position` when `Paused`.

#### 5.4 Untouchability, Tray Escape Hatch & Hotkeys
- **Window Styles:** `WS_POPUP`, extended styles `WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`.
- **Topmost Preservation:** While visible, periodically (every ~2 s) or on display/z-order events, re-assert `SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)` — never calling `SetForegroundWindow` or `SW_SHOW`.
- **System Tray (`Shell_NotifyIconW`):**
  - Procedural crisp in-memory `HICON` (zero external asset files required).
  - Tooltip shows app name + currently playing track (`rs-music-overlay — Artist - Title`).
  - Left double-click on tray icon: toggles visibility override.
  - Right-click context menu (Turkish labels matching Deniz's OS):
    - `Göster / Gizle (Ctrl+Alt+M)`
    - `Konumu Taşı / Kilitle (Ctrl+Alt+L)` *(checked when unlocked)*
    - `Sağ Üste Sıfırla`
    - *(separator)*
    - `Duraklatınca Gizle` *(checkbox, default ON)*
    - `Kaynak` submenu -> `Tüm Medyalar` *(default)* / `Sadece Spotify`
    - `Tema` submenu -> `Kapak Rengi (Adaptive)` *(default)* / `Koyu Cam` / `Sunset`
    - `Boyut` submenu -> `Küçük` / `Orta` *(default)* / `Büyük`
    - *(separator)*
    - `Çıkış`
- **Move Mode (Safe Repositioning):**
  - Triggered via Tray or `Ctrl+Alt+L`.
  - Temporarily removes `WS_EX_TRANSPARENT`, shows the card even if no music is playing (with a preview placeholder if idle), draws a crisp cyan dashed outline around the card, and allows dragging with left mouse button.
  - Drag coordinates are **strictly clamped inside Primary Monitor bounds** (`MonitorFromPoint((0,0), MONITOR_DEFAULTTOPRIMARY)`).
  - Locking back (`Ctrl+Alt+L`, `Esc`, right-clicking the unlocked card, or tray `Kilitle`) re-applies `WS_EX_TRANSPARENT | WS_EX_NOACTIVATE` and persists `(margin_right, margin_top)` to `MusicOverlayConfig.json`.
- **Global Hotkeys** (`RegisterHotKey`, non-fatal if already claimed by another app):
  - `Ctrl + Alt + M`: Manual Hide / Show toggle.
  - `Ctrl + Alt + L`: Toggle Move Mode.
- **Single-Instance Guard:** Named Win32 mutex (`Local\DenizRsMusicOverlaySingleInstance`); second launch exits silently with code `0`.

---

## 6. System Architecture & Concurrency Model

- **COM Apartment Isolation:** Win32 UI + Shell tray on STA (`COINIT_APARTMENTTHREADED`); WinRT SMTC + WIC thumbnail decoding on a dedicated MTA thread (`COINIT_MULTITHREADED`) communicating via `std::sync::mpsc` + `PostMessageW(hwnd, WM_APP_MEDIA_UPDATE, 0, 0)`.
- **Thumbnail Deduplication:** Cache last `(source_app, title, artist, album, thumbnail_byte_hash)`.
- **Zero Handle Leaks:** Reuse single `IWICBitmap`, `ID2D1RenderTarget`, `HDC`, `HBITMAP` per window size in RAII structs with deterministic `Drop`.
- **Atomic Config Persistence:** `MusicOverlayConfig.json` next to `.exe`, written atomically via temp file + replace, defaulting safely on missing/corrupt JSON.
- **Display Reconfiguration Safety:** Handle `WM_DISPLAYCHANGE` and `WM_DPICHANGED` by re-querying Primary Monitor `RECT` and clamping position.

---

## 7. Verification & Testing Strategy

TDD unit tests (`cargo test`) covering session selection, timeline math, album art letterbox crop & accent extraction, animation/marquee/auto-hide state machine, primary-monitor clamping, and config persistence; followed by `cargo clippy`, release build (`cargo build --release`), and live host verification against Spotify & Borderless Rocket League.
