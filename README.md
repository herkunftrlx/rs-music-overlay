<img width="286" height="95" alt="Ekran görüntüsü 2026-12-03 214342" src="https://github.com/user-attachments/assets/e68d608b-a4ed-4bf3-a045-9ba695d4e041" />

<img width="1919" height="1079" alt="Ekran görüntüsü 2026-12-03 214556" src="https://github.com/user-attachments/assets/b77a7d9c-d515-4c7d-889e-ef6f53980104" />

<img width="1919" height="1079" alt="Ekran görüntüsü 2026-12-03 214813" src="https://github.com/user-attachments/assets/5daa4fa1-7b50-4bcb-b8fb-c3151cf0c9ad" />

<img width="518" height="369" alt="Ekran görüntüsü 2026-12-03 215029" src="https://github.com/user-attachments/assets/3d70802c-3924-43ac-9d82-97a3e3479105" />

#  rs-music-overlay — Untouchable Top-Right Now-Playing HUD

[![Rust](https://img.shields.io/badge/Language-100%25_Pure_Rust-orange?logo=rust)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/Platform-Windows_11_x64-0078D6?logo=windows)](https://github.com/herkunftrlx/rs-music-overlay)
[![Binary Size](https://img.shields.io/badge/Portable_EXE-~389_KB-brightgreen)](https://github.com/herkunftrlx/rs-music-overlay/releases)
[![Anti-Cheat Safe](https://img.shields.io/badge/Game_Injection-None_(100%25_Safe)-blueviolet)](#architecture)
[![License](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

An ultra-lightweight (~389 KB), **100% click-through**, **non-focus-stealing** top-right **"Now Playing"** HUD for Windows 11 written in pure Rust.

Built for **Borderless Windowed gaming** and **screen recording / Instant Replay clips** (NVIDIA App Desktop Capture, OBS Display Capture) so your active track stays cleanly visible in the corner without ever absorbing a stray mouse click, stealing focus mid-match, or injecting into game processes.

---

##  Key Highlights

- ** Truly Untouchable (*Click-Through* & Focus-Safe):** Uses native Win32 `WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW` + `WM_MOUSEACTIVATE -> MA_NOACTIVATE`. Mouse clicks and aim movements pass straight through to your game or active app, and the overlay stays invisible to `Alt+Tab` and the taskbar.
- ** Capture & Anti-Cheat Friendly:** Zero DLL injection and zero DirectX/Vulkan hooking — renders cleanly via DWM `UpdateLayeredWindow` (`ULW_ALPHA`, premultiplied BGRA) over Borderless Windowed games and appears directly in NVIDIA App Instant Replay / Desktop Capture recordings.
- ** Zero GPU Queue Contention & 144Hz Safe:** Uses CPU-software Direct2D (`D2D1_RENDER_TARGET_TYPE_SOFTWARE`) + DirectWrite + WIC on a reusable top-down `DIBSection`. Strictly clamped inside the **Primary Monitor** so multi-monitor mixed-refresh setups never downclock DWM to 60Hz, with adaptive pacing (`0 Hz` idle / `10 Hz` playing / `30 Hz` animations & marquee).
- ** Native Windows SMTC (Zero API Keys / Zero Login):** Dedicated COM MTA background worker listens to `GlobalSystemMediaTransportControls` for Spotify Desktop, browsers (YouTube / YouTube Music), Apple Music, VLC, and more — with live timeline extrapolation, Turkish Unicode & color emoji support, and a one-click **"Sadece Spotify"** tray filter.
- ** Broadcast-Ready Glass Pill Design:**
  - Obsidian translucent card with soft outer elevation shadow, `56 × 56` rounded album cover (automatically cropping Spotify SMTC's black letterbox borders while preserving dark covers, and aspect-filling non-square 16:9 thumbnails), animated 3-bar equalizer, smooth marquee scroll for long titles, and slim progress bar + tabular timestamps.
  - **3 Themes:** `Kapak Rengi (Adaptive)` *(extracts readable accent color from album art)*, `Koyu Cam` *(Dark Glass)*, and `Sunset` (`#FFB25B` → `#C079F2`).
  - **3 Scale Presets:** `Küçük (0.85x)`, `Orta (1.0x)`, `Büyük (1.2x)`.
  - **Auto-Hide on Pause:** Dims subtly for 5 seconds when paused, then smoothly fades out and sleeps at `0 Hz` until playback resumes.
- ** Single Portable Executable:** ~389 KB standalone `.exe`, zero runtime installers, atomic `MusicOverlayConfig.json` stored beside the executable, single-instance mutex, no automatic startup registry bloat.

---

##  Controls & Shortcuts

| Control | Action |
|---|---|
| **`Ctrl + Alt + M`** | Toggle overlay visibility (Hide / Show) |
| **`Ctrl + Alt + L`** | Toggle **Move Mode** (temporarily unlocks dragging inside the Primary Monitor; press `Esc`, right-click the card, or press `Ctrl + Alt + L` again to lock back into click-through mode) |
| **Tray Left Double-Click** | Toggle overlay visibility |
| **Tray Right-Click** | Open Turkish quick menu: Visibility, Move Mode, Reset to Top-Right, Auto-Hide on Pause, Source (`Tüm Medyalar` / `Sadece Spotify`), Theme (`Adaptive` / `Koyu Cam` / `Sunset`), Size (`Küçük` / `Orta` / `Büyük`), Exit |

---

##  Architecture

```
SMTC Worker Thread (COM MTA)               Main UI Thread (Win32 STA)
────────────────────────────               ──────────────────────────
GlobalSystemMediaTransportControls  mpsc   Click-Through Topmost HWND
 + WinRT Event Subscriptions       ──────► OverlayStateMachine (fade/slide/marquee)
 + WIC Thumbnail Decode & Crop     WM_APP  Software Direct2D + DirectWrite + WIC
 + Dominant Accent Extraction              -> IWICBitmap (32bppPBGRA)
 + Hash Deduplication Cache                -> Top-Down DIBSection
                                           -> UpdateLayeredWindow (ULW_ALPHA)
```

---

##  Quick Start

### Option 1: Portable Binary
Download the latest `rs-music-overlay.exe` (or `rs-music-overlay-windows-x64.zip`) from [**Releases**](https://github.com/herkunftrlx/rs-music-overlay/releases) and double-click to run.

### Option 2: Build from Source
Requires Rust (`edition = "2024"`, Windows 10/11 x64):

```powershell
cargo test
cargo build --release
```

The standalone portable binary is written to `target\release\rs-music-overlay.exe`.

---

*Crafted with 🦀 by **Deniz (`@herkunftrlx`)***
