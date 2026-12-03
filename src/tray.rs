use crate::config::{OverlayConfig, ScalePreset, SourceFilter, ThemeMode};
use std::cell::Cell;
use std::ptr::null_mut;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject, GetDC, HGDIOBJ, ReleaseDC,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    HICON, HMENU, ICONINFO, MF_CHECKED, MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED,
    PostMessageW, SetForegroundWindow, TPM_BOTTOMALIGN, TPM_RIGHTBUTTON, TrackPopupMenu, WM_NULL,
};
use windows::core::{PCWSTR, w};

pub const WM_TRAYICON: u32 = 0x8000 + 2;

pub const CMD_TOGGLE_VIS: usize = 1001;
pub const CMD_TOGGLE_MOVE: usize = 1002;
pub const CMD_RESET_POS: usize = 1003;
pub const CMD_AUTO_HIDE: usize = 1004;
pub const CMD_SRC_ALL: usize = 1010;
pub const CMD_SRC_SPOTIFY: usize = 1011;
pub const CMD_THEME_ADAPTIVE: usize = 1020;
pub const CMD_THEME_DARK: usize = 1021;
pub const CMD_THEME_SUNSET: usize = 1022;
pub const CMD_SCALE_SMALL: usize = 1030;
pub const CMD_SCALE_MEDIUM: usize = 1031;
pub const CMD_SCALE_LARGE: usize = 1032;
pub const CMD_EXIT: usize = 1099;

const TRAY_UID: u32 = 1;

pub fn encode_tooltip_128(text: &str) -> [u16; 128] {
    let mut out = [0u16; 128];
    let mut pos = 0usize;
    let mut tmp = [0u16; 2];
    for ch in text.chars() {
        let encoded = ch.encode_utf16(&mut tmp);
        if pos + encoded.len() > 127 {
            break;
        }
        out[pos..pos + encoded.len()].copy_from_slice(encoded);
        pos += encoded.len();
    }
    out[pos] = 0;
    out
}

fn rounded_rect_sdf(px: f32, py: f32, cx: f32, cy: f32, half_w: f32, half_h: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (half_w - r);
    let qy = (py - cy).abs() - (half_h - r);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    outside + inside - r
}

fn dist_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let vx = bx - ax;
    let vy = by - ay;
    let wx = px - ax;
    let wy = py - ay;
    let len_sq = vx * vx + vy * vy;
    let t = if len_sq > 1e-6 {
        ((wx * vx + wy * vy) / len_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dx = px - (ax + vx * t);
    let dy = py - (ay + vy * t);
    (dx * dx + dy * dy).sqrt()
}

pub fn create_procedural_icon() -> windows::core::Result<HICON> {
    const SIZE: i32 = 32;
    unsafe {
        let screen_dc = GetDC(None);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: SIZE,
                biHeight: -SIZE,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = null_mut();
        let color_bmp = CreateDIBSection(Some(screen_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
        let _ = ReleaseDC(None, screen_dc);

        let pixels = std::slice::from_raw_parts_mut(bits as *mut u8, (SIZE * SIZE * 4) as usize);
        for y in 0..SIZE {
            for x in 0..SIZE {
                let px = x as f32 + 0.5;
                let py = y as f32 + 0.5;
                let idx = ((y * SIZE + x) * 4) as usize;

                let sdf = rounded_rect_sdf(px, py, 16.0, 16.0, 14.5, 14.5, 7.5);
                let bg_cov = (0.7 - sdf).clamp(0.0, 1.0);
                if bg_cov <= 0.001 {
                    pixels[idx..idx + 4].copy_from_slice(&[0, 0, 0, 0]);
                    continue;
                }

                // Koyu obsidyen zemin ve gün batımı-mor kenarlık vurgusu
                let t = ((px + py) / 64.0).clamp(0.0, 1.0);
                let border_r = 255.0 * (1.0 - t) + 192.0 * t;
                let border_g = 178.0 * (1.0 - t) + 121.0 * t;
                let border_b = 91.0 * (1.0 - t) + 242.0 * t;

                let mut r = 18.0f32;
                let mut g = 21.0f32;
                let mut b = 32.0f32;

                if sdf > -1.8 {
                    let ring = ((sdf + 1.8) / 1.4).clamp(0.0, 1.0);
                    r = r * (1.0 - ring) + border_r * ring;
                    g = g * (1.0 - ring) + border_g * ring;
                    b = b * (1.0 - ring) + border_b * ring;
                }

                // İçeride keskin çift sekizlik nota simgesi
                let d_left_head = (((px - 11.5) / 3.1).powi(2) + ((py - 21.5) / 2.4).powi(2)).sqrt() - 1.0;
                let d_right_head = (((px - 20.5) / 3.1).powi(2) + ((py - 19.8) / 2.4).powi(2)).sqrt() - 1.0;
                let d_stem_l = dist_segment(px, py, 14.0, 21.0, 14.0, 10.5) - 1.15;
                let d_stem_r = dist_segment(px, py, 23.0, 19.3, 23.0, 8.8) - 1.15;
                let d_beam = dist_segment(px, py, 13.6, 10.8, 23.4, 9.0) - 1.55;

                let note_cov = [
                    (0.5 - d_left_head * 2.5).clamp(0.0, 1.0),
                    (0.5 - d_right_head * 2.5).clamp(0.0, 1.0),
                    (0.7 - d_stem_l).clamp(0.0, 1.0),
                    (0.7 - d_stem_r).clamp(0.0, 1.0),
                    (0.7 - d_beam).clamp(0.0, 1.0),
                ]
                .into_iter()
                .fold(0.0f32, f32::max);

                r = r * (1.0 - note_cov) + 246.0 * note_cov;
                g = g * (1.0 - note_cov) + 248.0 * note_cov;
                b = b * (1.0 - note_cov) + 252.0 * note_cov;

                let a = (bg_cov * 255.0).round().clamp(0.0, 255.0) as u8;
                pixels[idx] = b.round().clamp(0.0, 255.0) as u8;
                pixels[idx + 1] = g.round().clamp(0.0, 255.0) as u8;
                pixels[idx + 2] = r.round().clamp(0.0, 255.0) as u8;
                pixels[idx + 3] = a;
            }
        }

        let mask_bmp = CreateBitmap(SIZE, SIZE, 1, 1, None);
        let icon_info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bmp,
            hbmColor: color_bmp,
        };
        let icon_res = CreateIconIndirect(&icon_info);
        let _ = DeleteObject(HGDIOBJ(color_bmp.0));
        let _ = DeleteObject(HGDIOBJ(mask_bmp.0));
        icon_res
    }
}

pub struct TrayIcon {
    hwnd: HWND,
    hicon: HICON,
    removed: Cell<bool>,
}

impl TrayIcon {
    pub fn create(hwnd: HWND) -> windows::core::Result<Self> {
        let hicon = create_procedural_icon()?;
        let tray = Self {
            hwnd,
            hicon,
            removed: Cell::new(false),
        };
        tray.add_to_shell("rs-music-overlay");
        Ok(tray)
    }

    pub fn re_add(&self, tooltip: &str) {
        self.removed.set(false);
        self.add_to_shell(tooltip);
    }

    fn add_to_shell(&self, tooltip: &str) {
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_UID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAYICON,
            hIcon: self.hicon,
            szTip: encode_tooltip_128(tooltip),
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        }
    }

    pub fn remove(&self) -> bool {
        if self.removed.replace(true) {
            return false;
        }
        if !self.hwnd.is_invalid() {
            let nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: TRAY_UID,
                ..Default::default()
            };
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
        }
        true
    }

    pub fn set_tooltip(&self, text: &str) {
        if self.removed.get() {
            return;
        }
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_UID,
            uFlags: NIF_TIP,
            szTip: encode_tooltip_128(text),
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        let _ = self.remove();
        unsafe {
            let _ = DestroyIcon(self.hicon);
        }
    }
}

pub fn show_context_menu(
    hwnd: HWND,
    cfg: &OverlayConfig,
    manual_hidden: bool,
    move_mode: bool,
) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let Ok(src_menu) = CreatePopupMenu() else {
            let _ = DestroyMenu(menu);
            return;
        };
        let Ok(theme_menu) = CreatePopupMenu() else {
            let _ = DestroyMenu(src_menu);
            let _ = DestroyMenu(menu);
            return;
        };
        let Ok(scale_menu) = CreatePopupMenu() else {
            let _ = DestroyMenu(theme_menu);
            let _ = DestroyMenu(src_menu);
            let _ = DestroyMenu(menu);
            return;
        };

        let check = |cond: bool| if cond { MF_STRING | MF_CHECKED } else { MF_STRING | MF_UNCHECKED };

        let _ = AppendMenuW(
            menu,
            check(!manual_hidden),
            CMD_TOGGLE_VIS,
            w!("Göster / Gizle (Ctrl+Alt+M)"),
        );
        let _ = AppendMenuW(
            menu,
            check(move_mode),
            CMD_TOGGLE_MOVE,
            w!("Konumu Taşı / Kilitle (Ctrl+Alt+L)"),
        );
        let _ = AppendMenuW(menu, MF_STRING, CMD_RESET_POS, w!("Sağ Üste Sıfırla"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

        let _ = AppendMenuW(
            menu,
            check(cfg.auto_hide_on_pause),
            CMD_AUTO_HIDE,
            w!("Duraklatınca Gizle"),
        );

        let _ = AppendMenuW(
            src_menu,
            check(cfg.source_filter == SourceFilter::AllMedia),
            CMD_SRC_ALL,
            w!("Tüm Medyalar"),
        );
        let _ = AppendMenuW(
            src_menu,
            check(cfg.source_filter == SourceFilter::SpotifyOnly),
            CMD_SRC_SPOTIFY,
            w!("Sadece Spotify"),
        );
        let _ = AppendMenuW(menu, MF_POPUP, src_menu.0 as usize, w!("Kaynak"));

        let _ = AppendMenuW(
            theme_menu,
            check(cfg.theme == ThemeMode::Adaptive),
            CMD_THEME_ADAPTIVE,
            w!("Kapak Rengi (Uyarlanabilir)"),
        );
        let _ = AppendMenuW(
            theme_menu,
            check(cfg.theme == ThemeMode::DarkGlass),
            CMD_THEME_DARK,
            w!("Koyu Cam"),
        );
        let _ = AppendMenuW(
            theme_menu,
            check(cfg.theme == ThemeMode::Sunset),
            CMD_THEME_SUNSET,
            w!("Gün Batımı"),
        );
        let _ = AppendMenuW(menu, MF_POPUP, theme_menu.0 as usize, w!("Tema"));

        let _ = AppendMenuW(
            scale_menu,
            check(cfg.scale == ScalePreset::Small),
            CMD_SCALE_SMALL,
            w!("Küçük"),
        );
        let _ = AppendMenuW(
            scale_menu,
            check(cfg.scale == ScalePreset::Medium),
            CMD_SCALE_MEDIUM,
            w!("Orta"),
        );
        let _ = AppendMenuW(
            scale_menu,
            check(cfg.scale == ScalePreset::Large),
            CMD_SCALE_LARGE,
            w!("Büyük"),
        );
        let _ = AppendMenuW(menu, MF_POPUP, scale_menu.0 as usize, w!("Boyut"));

        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, CMD_EXIT, w!("Çıkış"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
            pt.x,
            pt.y,
            None,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, Default::default(), Default::default());
        let _ = DestroyMenu(menu);
        let _ = HMENU(null_mut());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procedural_tray_icon_creates_and_destroys_cleanly() {
        let icon = create_procedural_icon().expect("prosedürel HICON oluşturma başarılı olmalı");
        assert!(!icon.is_invalid());
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyIcon(icon);
        }
    }

    #[test]
    fn tooltip_encoding_truncates_safely_within_128_u16_with_turkish_and_emoji() {
        let long = format!("rs-music-overlay — {} 🎵", "ŞarkıĞüöçİ".repeat(20));
        let buf = encode_tooltip_128(&long);
        assert_eq!(buf.len(), 128);
        assert_eq!(buf[127], 0);
        let nul_pos = buf.iter().position(|&c| c == 0).unwrap();
        assert!(String::from_utf16(&buf[..nul_pos]).is_ok());
    }

    #[test]
    fn tray_remove_is_idempotent_and_free_menu_fn_exists() {
        let hicon = create_procedural_icon().unwrap();
        let tray = TrayIcon {
            hwnd: HWND(null_mut()),
            hicon,
            removed: Cell::new(false),
        };
        // İlk remove çağrısı NIM_DELETE çalıştırır; ikincisi işlem yapmayıp false döndürür
        assert!(tray.remove());
        assert!(!tray.remove());
        // Serbest menü fonksiyonu imzasının &TrayIcon tutmadan derlendiğini doğrula
        let _fn_ptr: fn(HWND, &OverlayConfig, bool, bool) = show_context_menu;
    }
}
