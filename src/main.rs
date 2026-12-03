#![cfg_attr(not(test), windows_subsystem = "windows")]

use rs_music_overlay::config::{OverlayConfig, ScalePreset, SourceFilter, ThemeMode};
use rs_music_overlay::layout::{Rect, clamp_window_pos, compute_window_pos, window_pos_to_margins};
use rs_music_overlay::media::MediaSnapshot;
use rs_music_overlay::render::LayeredRenderer;
use rs_music_overlay::smtc::{SmtcWorker, WM_APP_MEDIA_UPDATE, run_diagnostics};
use rs_music_overlay::state::{OverlayStateMachine, RedrawCadence};
use rs_music_overlay::tray::{
    CMD_AUTO_HIDE, CMD_EXIT, CMD_RESET_POS, CMD_SCALE_LARGE, CMD_SCALE_MEDIUM, CMD_SCALE_SMALL,
    CMD_SRC_ALL, CMD_SRC_SPOTIFY, CMD_THEME_ADAPTIVE, CMD_THEME_DARK, CMD_THEME_SUNSET,
    CMD_TOGGLE_MOVE, CMD_TOGGLE_VIS, TrayIcon, WM_TRAYICON, show_context_menu,
};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT,
    POINT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, SetConsoleOutputCP,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, ReleaseCapture, SetCapture,
    UnregisterHotKey, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWL_EXSTYLE, GetCursorPos,
    GetMessageW, GetWindowLongPtrW, HWND_TOPMOST, IDC_ARROW, IDC_SIZEALL, KillTimer, LoadCursorW,
    MA_NOACTIVATE, MSG, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SW_HIDE,
    SW_SHOWNOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, WM_CAPTURECHANGED,
    WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_HOTKEY, WM_KEYDOWN,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_RBUTTONUP,
    WM_SETCURSOR, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::w;

const TIMER_RENDER: usize = 1;
const TIMER_TOPMOST: usize = 2;
const TOPMOST_WATCHDOG_MS: u32 = 2000;

const HOTKEY_TOGGLE: i32 = 1;
const HOTKEY_MOVE: i32 = 2;

struct SingleInstanceGuard(HANDLE);

impl SingleInstanceGuard {
    fn acquire() -> Option<Self> {
        unsafe {
            let handle =
                CreateMutexW(None, false, w!("Local\\DenizRsMusicOverlaySingleInstance")).ok()?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(handle);
                return None;
            }
            Some(Self(handle))
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

struct ComStaGuard {
    should_uninit: bool,
}

impl ComStaGuard {
    fn init() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self {
            should_uninit: hr.is_ok(),
        }
    }
}

impl Drop for ComStaGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe { CoUninitialize() };
        }
    }
}

fn primary_monitor_rect() -> Rect {
    unsafe {
        let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut info).as_bool() {
            Rect {
                left: info.rcMonitor.left,
                top: info.rcMonitor.top,
                right: info.rcMonitor.right,
                bottom: info.rcMonitor.bottom,
            }
        } else {
            Rect {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }
        }
    }
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

struct AppState {
    hwnd: HWND,
    config_path: PathBuf,
    config: OverlayConfig,
    monitor: Rect,
    win_x: i32,
    win_y: i32,
    start_instant: Instant,
    state: OverlayStateMachine,
    renderer: LayeredRenderer,
    tray: TrayIcon,
    smtc_worker: SmtcWorker,
    smtc_rx: Receiver<Option<MediaSnapshot>>,
    current_tooltip: String,
    window_shown: bool,
    active_cadence: RedrawCadence,
    topmost_timer_active: bool,
    dragging: bool,
    drag_offset_x: i32,
    drag_offset_y: i32,
    taskbar_created_msg: u32,
}

thread_local! {
    static APP: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

impl AppState {
    fn elapsed_ms(&self) -> u64 {
        self.start_instant.elapsed().as_millis() as u64
    }

    fn save_config(&self) {
        let _ = self.config.save_atomic(&self.config_path);
    }

    fn recompute_position(&mut self) {
        self.monitor = primary_monitor_rect();
        let m = self.renderer.metrics();
        let (x, y) = compute_window_pos(
            self.monitor,
            m,
            self.config.margin_right,
            self.config.margin_top,
        );
        self.win_x = x;
        self.win_y = y;
    }

    fn apply_window_ex_style(&self) {
        let locked_ex =
            WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        let unlocked_ex = WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TOOLWINDOW;
        let target = if self.state.is_move_mode() {
            unlocked_ex.0 as isize
        } else {
            locked_ex.0 as isize
        };
        unsafe {
            let current = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            if current != target {
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, target);
                let _ = SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }
    }

    fn sync_timers(&mut self) {
        let target = self.state.cadence();
        if target != self.active_cadence {
            self.active_cadence = target;
            unsafe {
                match target {
                    RedrawCadence::Idle => {
                        let _ = KillTimer(Some(self.hwnd), TIMER_RENDER);
                    }
                    RedrawCadence::Slow10Hz => {
                        let _ = SetTimer(Some(self.hwnd), TIMER_RENDER, 100, None);
                    }
                    RedrawCadence::Active30Hz => {
                        let _ = SetTimer(Some(self.hwnd), TIMER_RENDER, 33, None);
                    }
                }
            }
        }

        if self.window_shown && !self.topmost_timer_active {
            self.topmost_timer_active = true;
            unsafe {
                let _ = SetTimer(Some(self.hwnd), TIMER_TOPMOST, TOPMOST_WATCHDOG_MS, None);
            }
        } else if !self.window_shown && self.topmost_timer_active {
            self.topmost_timer_active = false;
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_TOPMOST);
            }
        }
    }

    fn drain_media_updates(&mut self) {
        let mut latest: Option<Option<MediaSnapshot>> = None;
        while let Ok(snap) = self.smtc_rx.try_recv() {
            latest = Some(snap);
        }
        if let Some(snap) = latest {
            let tooltip = match &snap {
                Some(m) if !m.artist.is_empty() => {
                    format!("rs-music-overlay — {} - {}", m.artist, m.title)
                }
                Some(m) => format!("rs-music-overlay — {}", m.title),
                None => "rs-music-overlay".to_string(),
            };
            if tooltip != self.current_tooltip {
                self.current_tooltip = tooltip;
                self.tray.set_tooltip(&self.current_tooltip);
            }
            let now_ms = self.elapsed_ms();
            self.state.on_media_update(snap, now_ms);
        }
    }

    fn render_and_present(&mut self) {
        let now_ms = self.elapsed_ms();
        let frame = self.state.tick(now_ms, now_unix_ms());

        if !frame.visible {
            if self.window_shown {
                self.window_shown = false;
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
            }
            self.sync_timers();
            return;
        }

        if let Ok(measure) = self.renderer.render_to_buffer(&frame, self.config.theme) {
            self.state
                .set_title_overflow(measure.title_width_px, measure.slot_width_px);
            let _ = self.renderer.present(self.hwnd, self.win_x, self.win_y);
            if !self.window_shown {
                self.window_shown = true;
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                    let _ = SetWindowPos(
                        self.hwnd,
                        Some(HWND_TOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
        }
        self.sync_timers();
    }

    fn set_move_mode(&mut self, active: bool) {
        if self.state.is_move_mode() == active {
            return;
        }
        if !active && self.dragging {
            self.dragging = false;
            unsafe {
                let _ = ReleaseCapture();
            }
        }
        let now_ms = self.elapsed_ms();
        self.state.set_move_mode(active, now_ms);
        self.apply_window_ex_style();
        if !active {
            let m = self.renderer.metrics();
            let (mr, mt) = window_pos_to_margins(self.monitor, m, self.win_x, self.win_y);
            self.config.margin_right = mr;
            self.config.margin_top = mt;
            self.save_config();
        }
        self.render_and_present();
    }

    fn handle_command(&mut self, cmd: usize) {
        let now_ms = self.elapsed_ms();
        match cmd {
            CMD_TOGGLE_VIS => {
                self.state.toggle_manual_hidden(now_ms);
                self.render_and_present();
            }
            CMD_TOGGLE_MOVE => {
                let next = !self.state.is_move_mode();
                self.set_move_mode(next);
            }
            CMD_RESET_POS => {
                self.config.margin_right = 20;
                self.config.margin_top = 20;
                self.recompute_position();
                self.save_config();
                self.render_and_present();
            }
            CMD_AUTO_HIDE => {
                self.config.auto_hide_on_pause = !self.config.auto_hide_on_pause;
                self.state
                    .set_auto_hide(self.config.auto_hide_on_pause, now_ms);
                self.save_config();
                self.render_and_present();
            }
            CMD_SRC_ALL => {
                self.config.source_filter = SourceFilter::AllMedia;
                self.smtc_worker.set_filter(SourceFilter::AllMedia);
                self.save_config();
            }
            CMD_SRC_SPOTIFY => {
                self.config.source_filter = SourceFilter::SpotifyOnly;
                self.smtc_worker.set_filter(SourceFilter::SpotifyOnly);
                self.save_config();
            }
            CMD_THEME_ADAPTIVE => {
                self.config.theme = ThemeMode::Adaptive;
                self.save_config();
                self.render_and_present();
            }
            CMD_THEME_DARK => {
                self.config.theme = ThemeMode::DarkGlass;
                self.save_config();
                self.render_and_present();
            }
            CMD_THEME_SUNSET => {
                self.config.theme = ThemeMode::Sunset;
                self.save_config();
                self.render_and_present();
            }
            CMD_SCALE_SMALL | CMD_SCALE_MEDIUM | CMD_SCALE_LARGE => {
                let preset = match cmd {
                    CMD_SCALE_SMALL => ScalePreset::Small,
                    CMD_SCALE_LARGE => ScalePreset::Large,
                    _ => ScalePreset::Medium,
                };
                self.config.scale = preset;
                self.state.set_scale(preset.factor());
                if self.renderer.resize(preset).is_ok() {
                    self.recompute_position();
                }
                self.save_config();
                self.render_and_present();
            }
            CMD_EXIT => unsafe {
                let _ = DestroyWindow(self.hwnd);
            },
            _ => {}
        }
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_MOUSEACTIVATE {
        let is_move = APP.with(|cell| {
            cell.try_borrow()
                .ok()
                .and_then(|g| g.as_ref().map(|a| a.state.is_move_mode()))
                .unwrap_or(false)
        });
        if !is_move {
            return LRESULT(MA_NOACTIVATE as isize);
        }
    }

    if msg == WM_TRAYICON {
        let event = (lparam.0 & 0xFFFF) as u32;
        if event == WM_LBUTTONDBLCLK {
            APP.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut()
                    && let Some(app) = g.as_mut()
                {
                    let now_ms = app.elapsed_ms();
                    app.state.toggle_manual_hidden(now_ms);
                    app.render_and_present();
                }
            });
            return LRESULT(0);
        }
        if event == WM_RBUTTONUP {
            // RefCell yeniden girişini önlemek için TrackPopupMenu çağrısından önce durumu anlık kopyala
            let menu_info = APP.with(|cell| {
                cell.try_borrow().ok().and_then(|g| {
                    g.as_ref().map(|a| {
                        (
                            a.config.clone(),
                            a.state.is_manual_hidden(),
                            a.state.is_move_mode(),
                        )
                    })
                })
            });
            if let Some((cfg, manual_hidden, move_mode)) = menu_info {
                show_context_menu(hwnd, &cfg, manual_hidden, move_mode);
            }
            return LRESULT(0);
        }
        return LRESULT(0);
    }

    match msg {
        WM_APP_MEDIA_UPDATE => {
            APP.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut()
                    && let Some(app) = g.as_mut()
                {
                    app.drain_media_updates();
                    app.render_and_present();
                }
            });
            LRESULT(0)
        }
        WM_TIMER => {
            match wparam.0 {
                TIMER_RENDER => {
                    APP.with(|cell| {
                        if let Ok(mut g) = cell.try_borrow_mut()
                            && let Some(app) = g.as_mut()
                        {
                            app.render_and_present();
                        }
                    });
                }
                TIMER_TOPMOST => {
                    let should_assert = APP.with(|cell| {
                        cell.try_borrow()
                            .ok()
                            .and_then(|g| g.as_ref().map(|a| a.window_shown))
                            .unwrap_or(false)
                    });
                    if should_assert {
                        unsafe {
                            let _ = SetWindowPos(
                                hwnd,
                                Some(HWND_TOPMOST),
                                0,
                                0,
                                0,
                                0,
                                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                            );
                        }
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_HOTKEY => {
            match wparam.0 as i32 {
                HOTKEY_TOGGLE => {
                    APP.with(|cell| {
                        if let Ok(mut g) = cell.try_borrow_mut()
                            && let Some(app) = g.as_mut()
                        {
                            let now_ms = app.elapsed_ms();
                            app.state.toggle_manual_hidden(now_ms);
                            app.render_and_present();
                        }
                    });
                }
                HOTKEY_MOVE => {
                    APP.with(|cell| {
                        if let Ok(mut g) = cell.try_borrow_mut()
                            && let Some(app) = g.as_mut()
                        {
                            let next = !app.state.is_move_mode();
                            app.set_move_mode(next);
                        }
                    });
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let cmd = wparam.0 & 0xFFFF;
            if cmd == CMD_EXIT {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            } else {
                APP.with(|cell| {
                    if let Ok(mut g) = cell.try_borrow_mut()
                        && let Some(app) = g.as_mut()
                    {
                        app.handle_command(cmd);
                    }
                });
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            APP.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut()
                    && let Some(app) = g.as_mut()
                    && app.state.is_move_mode()
                {
                    let mut pt = POINT::default();
                    unsafe {
                        let _ = GetCursorPos(&mut pt);
                        SetCapture(hwnd);
                    }
                    app.dragging = true;
                    app.drag_offset_x = pt.x - app.win_x;
                    app.drag_offset_y = pt.y - app.win_y;
                }
            });
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            APP.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut()
                    && let Some(app) = g.as_mut()
                    && app.dragging
                    && app.state.is_move_mode()
                {
                    let mut pt = POINT::default();
                    unsafe {
                        let _ = GetCursorPos(&mut pt);
                    }
                    let m = app.renderer.metrics();
                    let raw_x = pt.x - app.drag_offset_x;
                    let raw_y = pt.y - app.drag_offset_y;
                    let (cx, cy) = clamp_window_pos(app.monitor, m.window_w, m.window_h, raw_x, raw_y);
                    if cx != app.win_x || cy != app.win_y {
                        app.win_x = cx;
                        app.win_y = cy;
                        unsafe {
                            let _ = SetWindowPos(
                                hwnd,
                                None,
                                cx,
                                cy,
                                0,
                                0,
                                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                            );
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED => {
            APP.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut()
                    && let Some(app) = g.as_mut()
                    && app.dragging
                {
                    app.dragging = false;
                    if msg == WM_LBUTTONUP {
                        unsafe {
                            let _ = ReleaseCapture();
                        }
                    }
                    let m = app.renderer.metrics();
                    let (mr, mt) = window_pos_to_margins(app.monitor, m, app.win_x, app.win_y);
                    app.config.margin_right = mr;
                    app.config.margin_top = mt;
                    app.save_config();
                }
            });
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            APP.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut()
                    && let Some(app) = g.as_mut()
                    && app.state.is_move_mode()
                {
                    app.set_move_mode(false);
                }
            });
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 == VK_ESCAPE.0 as usize {
                APP.with(|cell| {
                    if let Ok(mut g) = cell.try_borrow_mut()
                        && let Some(app) = g.as_mut()
                        && app.state.is_move_mode()
                    {
                        app.set_move_mode(false);
                    }
                });
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let is_move = APP.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|a| a.state.is_move_mode()))
                    .unwrap_or(false)
            });
            unsafe {
                let cursor_id = if is_move { IDC_SIZEALL } else { IDC_ARROW };
                if let Ok(cur) = LoadCursorW(None, cursor_id) {
                    windows::Win32::UI::WindowsAndMessaging::SetCursor(Some(cur));
                }
            }
            LRESULT(1)
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            APP.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut()
                    && let Some(app) = g.as_mut()
                {
                    app.recompute_position();
                    app.render_and_present();
                }
            });
            LRESULT(0)
        }
        WM_CLOSE => {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            APP.with(|cell| {
                if let Ok(g) = cell.try_borrow()
                    && let Some(app) = g.as_ref()
                {
                    let _ = app.tray.remove();
                }
            });
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_RENDER);
                let _ = KillTimer(Some(hwnd), TIMER_TOPMOST);
                let _ = UnregisterHotKey(Some(hwnd), HOTKEY_TOGGLE);
                let _ = UnregisterHotKey(Some(hwnd), HOTKEY_MOVE);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => {
            let re_add_tooltip = APP.with(|cell| {
                cell.try_borrow().ok().and_then(|g| {
                    g.as_ref().and_then(|a| {
                        if a.taskbar_created_msg != 0 && msg == a.taskbar_created_msg {
                            Some(a.current_tooltip.clone())
                        } else {
                            None
                        }
                    })
                })
            });
            if let Some(tip) = re_add_tooltip {
                APP.with(|cell| {
                    if let Ok(g) = cell.try_borrow()
                        && let Some(app) = g.as_ref()
                    {
                        app.tray.re_add(&tip);
                    }
                });
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

fn main() {
    if let Some(arg) = std::env::args().nth(1) {
        match arg.as_str() {
            "--diagnose" | "--check" => {
                unsafe {
                    let _ = AttachConsole(ATTACH_PARENT_PROCESS);
                    let _ = SetConsoleOutputCP(65001);
                }
                let config_path = OverlayConfig::default_config_path();
                let config = OverlayConfig::load_from_path(&config_path);
                println!("yapilandirma_yolu={}", config_path.display());
                println!(
                    "kaynak_filtresi={:?} duraklatinca_gizle={} tema={:?} boyut={:?}",
                    config.source_filter, config.auto_hide_on_pause, config.theme, config.scale
                );
                println!("{}", run_diagnostics(config.source_filter));
                return;
            }
            "--help" | "-h" => {
                unsafe {
                    let _ = AttachConsole(ATTACH_PARENT_PROCESS);
                    let _ = SetConsoleOutputCP(65001);
                }
                println!("rs-music-overlay — tıklama geçiren Şu An Çalan katmanı");
                println!();
                println!("Kullanım:");
                println!("  rs-music-overlay.exe             Katmanı çalıştır");
                println!("  rs-music-overlay.exe --diagnose  SMTC, WASAPI ses ve pencere yedeği tanılama çıktısını yazdır");
                println!("  rs-music-overlay.exe --check     --diagnose için kısa takma ad");
                return;
            }
            _ => {}
        }
    }

    let Some(_instance_guard) = SingleInstanceGuard::acquire() else {
        return;
    };

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let _com_sta = ComStaGuard::init();

    let config_path = OverlayConfig::default_config_path();
    let config = OverlayConfig::load_from_path(&config_path);

    let Ok(renderer) = LayeredRenderer::new(config.scale) else {
        return;
    };
    let monitor = primary_monitor_rect();
    let metrics = renderer.metrics();
    let (win_x, win_y) = compute_window_pos(monitor, metrics, config.margin_right, config.margin_top);

    let hwnd = unsafe {
        let h_module = match GetModuleHandleW(None) {
            Ok(m) => m,
            Err(_) => return,
        };
        let h_instance = HINSTANCE(h_module.0);
        let class_name = w!("DenizRsMusicOverlayClass");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            hInstance: h_instance,
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let ex_style =
            WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        match CreateWindowExW(
            ex_style,
            class_name,
            w!("rs-music-overlay"),
            WS_POPUP,
            win_x,
            win_y,
            metrics.window_w,
            metrics.window_h,
            None,
            None,
            Some(h_instance),
            None,
        ) {
            Ok(h) => h,
            Err(_) => return,
        }
    };

    let Ok(tray) = TrayIcon::create(hwnd) else {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return;
    };

    // Genel kısayolları kritik olmayan şekilde kaydet (başka uygulama almışsa tepsi tam işlevsel kalır)
    unsafe {
        let mods = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
        let _ = RegisterHotKey(Some(hwnd), HOTKEY_TOGGLE, mods, b'M' as u32);
        let _ = RegisterHotKey(Some(hwnd), HOTKEY_MOVE, mods, b'L' as u32);
    }

    let taskbar_created_msg = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    let (smtc_worker, smtc_rx) = SmtcWorker::spawn(hwnd.0 as isize, config.source_filter);

    let mut state = OverlayStateMachine::new(config.auto_hide_on_pause);
    state.set_scale(config.scale.factor());
    let app = AppState {
        hwnd,
        config_path,
        config,
        monitor,
        win_x,
        win_y,
        start_instant: Instant::now(),
        state,
        renderer,
        tray,
        smtc_worker,
        smtc_rx,
        current_tooltip: "rs-music-overlay".to_string(),
        window_shown: false,
        active_cadence: RedrawCadence::Idle,
        topmost_timer_active: false,
        dragging: false,
        drag_offset_x: 0,
        drag_offset_y: 0,
        taskbar_created_msg,
    };

    APP.with(|cell| {
        *cell.borrow_mut() = Some(app);
    });

    // Standart Win32 mesaj döngüsünü çalıştır
    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    // AppState'i temizce bırak (SMTC işçisini bekler, tepsi simgesini kaldırır, GDI/D2D/WIC kaynaklarını serbest bırakır)
    APP.with(|cell| {
        *cell.borrow_mut() = None;
    });
}
