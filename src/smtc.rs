use crate::artwork::{
    DEFAULT_ADAPTIVE_ACCENT, RgbaImage, crop_letterbox, extract_accent_color, hash_bytes,
};
use crate::config::{Rgb, SourceFilter};
use crate::media::{
    MediaSnapshot, MediaTimeline, PlaybackStatus, RawSession, normalize_title, select_best_session,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession, GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Storage::Streams::{DataReader, IRandomAccessStreamReference};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppRGBA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub const WM_APP_MEDIA_UPDATE: u32 = 0x8000 + 1;

const FILETIME_UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;
const MAX_THUMBNAIL_BYTES: u64 = 16 * 1024 * 1024;
const MAX_IMAGE_DIM: u32 = 4096;
const RECONCILE_INTERVAL: Duration = Duration::from_secs(2);

pub enum SmtcCommand {
    SetFilter(SourceFilter),
    ForceRefresh,
    Shutdown,
}

#[derive(Default)]
struct WakeSignal {
    dirty: Mutex<bool>,
    cv: Condvar,
}

impl WakeSignal {
    fn notify(&self) {
        if let Ok(mut guard) = self.dirty.lock() {
            *guard = true;
            self.cv.notify_all();
        }
    }

    fn wait_timeout(&self, timeout: Duration) {
        if let Ok(mut guard) = self.dirty.lock() {
            if !*guard {
                let res = self.cv.wait_timeout(guard, timeout);
                if let Ok((mut g, _)) = res {
                    *g = false;
                }
            } else {
                *guard = false;
            }
        }
    }
}

struct ComMtaGuard {
    should_uninit: bool,
}

impl ComMtaGuard {
    fn init() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self {
            should_uninit: hr.is_ok(),
        }
    }
}

impl Drop for ComMtaGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe { CoUninitialize() };
        }
    }
}

pub struct SmtcWorker {
    cmd_tx: Sender<SmtcCommand>,
    signal: Arc<WakeSignal>,
    handle: Option<JoinHandle<()>>,
}

impl SmtcWorker {
    pub fn spawn(
        notify_hwnd: isize,
        initial_filter: SourceFilter,
    ) -> (Self, Receiver<Option<MediaSnapshot>>) {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (snap_tx, snap_rx) = mpsc::channel();
        let signal = Arc::new(WakeSignal::default());
        let worker_signal = Arc::clone(&signal);

        let handle = thread::Builder::new()
            .name("smtc-worker".into())
            .spawn(move || {
                worker_loop(notify_hwnd, initial_filter, cmd_rx, snap_tx, worker_signal);
            })
            .expect("failed to spawn smtc-worker thread");

        (
            Self {
                cmd_tx,
                signal,
                handle: Some(handle),
            },
            snap_rx,
        )
    }

    pub fn set_filter(&self, filter: SourceFilter) {
        let _ = self.cmd_tx.send(SmtcCommand::SetFilter(filter));
        self.signal.notify();
    }

    pub fn force_refresh(&self) {
        let _ = self.cmd_tx.send(SmtcCommand::ForceRefresh);
        self.signal.notify();
    }
}

impl Drop for SmtcWorker {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(SmtcCommand::Shutdown);
        self.signal.notify();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

pub fn decode_image_bytes_wic(bytes: &[u8]) -> Option<RgbaImage> {
    if bytes.is_empty() {
        return None;
    }
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = factory.CreateStream().ok()?;
        stream.InitializeFromMemory(bytes).ok()?;
        let decoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let mut w = 0u32;
        let mut h = 0u32;
        frame.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 || w > MAX_IMAGE_DIM || h > MAX_IMAGE_DIM {
            return None;
        }
        let converter = factory.CreateFormatConverter().ok()?;
        converter
            .Initialize(
                &frame,
                &GUID_WICPixelFormat32bppRGBA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;
        let stride = w.checked_mul(4)?;
        let byte_len = (stride as usize).checked_mul(h as usize)?;
        let mut pixels = vec![0u8; byte_len];
        converter
            .CopyPixels(std::ptr::null(), stride, &mut pixels)
            .ok()?;
        Some(RgbaImage {
            width: w,
            height: h,
            pixels,
        })
    }
}

struct CachedArt {
    track_key: (String, String, String, String),
    hash: u64,
    cover: Option<Arc<RgbaImage>>,
    accent: Rgb,
}

struct SessionRegistration {
    session: GlobalSystemMediaTransportControlsSession,
    media_token: i64,
    playback_token: i64,
    timeline_token: i64,
}

impl SessionRegistration {
    fn attach(
        session: GlobalSystemMediaTransportControlsSession,
        signal: &Arc<WakeSignal>,
        media_props_dirty: &Arc<AtomicBool>,
    ) -> Self {
        let s1 = Arc::clone(signal);
        let d1 = Arc::clone(media_props_dirty);
        let media_token = session
            .MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                d1.store(true, Ordering::Release);
                s1.notify();
                Ok(())
            }))
            .unwrap_or(0);

        let s2 = Arc::clone(signal);
        let playback_token = session
            .PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                s2.notify();
                Ok(())
            }))
            .unwrap_or(0);

        let s3 = Arc::clone(signal);
        let timeline_token = session
            .TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
                s3.notify();
                Ok(())
            }))
            .unwrap_or(0);

        Self {
            session,
            media_token,
            playback_token,
            timeline_token,
        }
    }

    fn detach(&self) {
        if self.media_token != 0 {
            let _ = self.session.RemoveMediaPropertiesChanged(self.media_token);
        }
        if self.playback_token != 0 {
            let _ = self.session.RemovePlaybackInfoChanged(self.playback_token);
        }
        if self.timeline_token != 0 {
            let _ = self.session.RemoveTimelinePropertiesChanged(self.timeline_token);
        }
    }
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn ticks_to_ms(ticks: i64) -> u64 {
    (ticks.max(0) / 10_000) as u64
}

fn map_playback_status(
    status: GlobalSystemMediaTransportControlsSessionPlaybackStatus,
) -> PlaybackStatus {
    match status {
        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing => PlaybackStatus::Playing,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused => PlaybackStatus::Paused,
        _ => PlaybackStatus::Stopped,
    }
}

fn read_thumbnail_bytes(thumb: &IRandomAccessStreamReference) -> Option<Vec<u8>> {
    let stream = thumb.OpenReadAsync().ok()?.join().ok()?;
    let size = stream.Size().ok()?;
    if size == 0 || size > MAX_THUMBNAIL_BYTES {
        let _ = stream.Close();
        return None;
    }
    let input = stream.GetInputStreamAt(0).ok()?;
    let reader = DataReader::CreateDataReader(&input).ok()?;
    let loaded = reader.LoadAsync(size as u32).ok()?.join().ok()?;
    let mut bytes = vec![0u8; loaded as usize];
    let ok = reader.ReadBytes(&mut bytes).is_ok();
    let _ = reader.Close();
    let _ = stream.Close();
    if ok && !bytes.is_empty() {
        Some(bytes)
    } else {
        None
    }
}

struct SessionEntry {
    raw: RawSession,
    raw_universal_time: i64,
    thumbnail: Option<IRandomAccessStreamReference>,
}

fn collect_sessions(
    manager: &GlobalSystemMediaTransportControlsSessionManager,
    order_counter: &mut u64,
) -> Vec<SessionEntry> {
    let current_app = manager
        .GetCurrentSession()
        .ok()
        .and_then(|s| s.SourceAppUserModelId().ok())
        .map(|h| h.to_string_lossy());

    let Ok(list) = manager.GetSessions() else {
        return Vec::new();
    };
    let count = list.Size().unwrap_or(0);
    let mut out = Vec::with_capacity(count as usize);

    for idx in 0..count {
        let Ok(session) = list.GetAt(idx) else {
            continue;
        };
        let app_id = session
            .SourceAppUserModelId()
            .map(|h| h.to_string_lossy())
            .unwrap_or_default();
        let is_current = current_app
            .as_deref()
            .is_some_and(|cur| cur.eq_ignore_ascii_case(&app_id));

        let Ok(pb) = session.GetPlaybackInfo() else {
            continue;
        };
        let status = pb
            .PlaybackStatus()
            .map(map_playback_status)
            .unwrap_or(PlaybackStatus::Stopped);
        let playback_rate = pb
            .PlaybackRate()
            .ok()
            .and_then(|r| r.Value().ok())
            .unwrap_or(1.0);

        let props = session
            .TryGetMediaPropertiesAsync()
            .ok()
            .and_then(|op| op.join().ok());
        let (title, artist, album, thumbnail) = match props {
            Some(p) => (
                p.Title().map(|h| h.to_string_lossy()).unwrap_or_default(),
                p.Artist().map(|h| h.to_string_lossy()).unwrap_or_default(),
                p.AlbumTitle().map(|h| h.to_string_lossy()).unwrap_or_default(),
                p.Thumbnail().ok(),
            ),
            None => (String::new(), String::new(), String::new(), None),
        };

        let (timeline, raw_universal_time) = session
            .GetTimelineProperties()
            .ok()
            .map(|tl| {
                let raw_ut = tl.LastUpdatedTime().map(|dt| dt.UniversalTime).unwrap_or(0);
                (
                    MediaTimeline {
                        start_ms: tl.StartTime().map(|t| ticks_to_ms(t.Duration)).unwrap_or(0),
                        position_ms: tl.Position().map(|t| ticks_to_ms(t.Duration)).unwrap_or(0),
                        end_ms: tl.EndTime().map(|t| ticks_to_ms(t.Duration)).unwrap_or(0),
                        last_updated_unix_ms: 0,
                        playback_rate,
                    },
                    raw_ut,
                )
            })
            .unwrap_or_else(|| (MediaTimeline::default(), 0));

        *order_counter += 1;
        out.push(SessionEntry {
            raw: RawSession {
                app_id,
                is_current,
                status,
                title,
                artist,
                album,
                timeline,
                updated_order: *order_counter,
            },
            raw_universal_time,
            thumbnail,
        });
    }

    out
}

fn attach_all_sessions(
    manager: &GlobalSystemMediaTransportControlsSessionManager,
    signal: &Arc<WakeSignal>,
    media_props_dirty: &Arc<AtomicBool>,
    registrations: &mut Vec<SessionRegistration>,
) {
    for reg in registrations.drain(..) {
        reg.detach();
    }
    if let Ok(list) = manager.GetSessions() {
        let count = list.Size().unwrap_or(0);
        for idx in 0..count {
            if let Ok(session) = list.GetAt(idx) {
                registrations.push(SessionRegistration::attach(
                    session,
                    signal,
                    media_props_dirty,
                ));
            }
        }
    }
}

fn notify_ui(notify_hwnd: isize) {
    if notify_hwnd != 0 {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(notify_hwnd as *mut core::ffi::c_void)),
                WM_APP_MEDIA_UPDATE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

fn worker_loop(
    notify_hwnd: isize,
    mut filter: SourceFilter,
    cmd_rx: Receiver<SmtcCommand>,
    snap_tx: Sender<Option<MediaSnapshot>>,
    signal: Arc<WakeSignal>,
) {
    let _com = ComMtaGuard::init();

    let manager = match GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
        .and_then(|op| op.join())
    {
        Ok(m) => m,
        Err(_) => {
            let _ = snap_tx.send(None);
            notify_ui(notify_hwnd);
            return;
        }
    };

    let sessions_dirty = Arc::new(Mutex::new(true));
    let media_props_dirty = Arc::new(AtomicBool::new(true));
    let sig_sess = Arc::clone(&signal);
    let dirty_sess = Arc::clone(&sessions_dirty);
    let mpd_sess = Arc::clone(&media_props_dirty);
    let sessions_token = manager
        .SessionsChanged(&TypedEventHandler::new(move |_, _| {
            if let Ok(mut g) = dirty_sess.lock() {
                *g = true;
            }
            mpd_sess.store(true, Ordering::Release);
            sig_sess.notify();
            Ok(())
        }))
        .unwrap_or(0);

    let sig_cur = Arc::clone(&signal);
    let mpd_cur = Arc::clone(&media_props_dirty);
    let current_token = manager
        .CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
            mpd_cur.store(true, Ordering::Release);
            sig_cur.notify();
            Ok(())
        }))
        .unwrap_or(0);

    let mut registrations: Vec<SessionRegistration> = Vec::new();
    let mut cached_art: Option<CachedArt> = None;
    let mut last_active_app: Option<String> = None;
    let mut last_emitted: Option<Option<MediaSnapshot>> = None;
    let mut order_counter = 0u64;

    loop {
        let mut force_emit = false;
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                SmtcCommand::SetFilter(f) => {
                    filter = f;
                    media_props_dirty.store(true, Ordering::Release);
                    force_emit = true;
                }
                SmtcCommand::ForceRefresh => {
                    media_props_dirty.store(true, Ordering::Release);
                    force_emit = true;
                }
                SmtcCommand::Shutdown => {
                    for reg in registrations.drain(..) {
                        reg.detach();
                    }
                    if sessions_token != 0 {
                        let _ = manager.RemoveSessionsChanged(sessions_token);
                    }
                    if current_token != 0 {
                        let _ = manager.RemoveCurrentSessionChanged(current_token);
                    }
                    return;
                }
            }
        }

        let need_reattach = sessions_dirty
            .lock()
            .map(|mut g| {
                let was = *g;
                *g = false;
                was
            })
            .unwrap_or(false);
        if need_reattach {
            attach_all_sessions(&manager, &signal, &media_props_dirty, &mut registrations);
        }

        let props_dirty = media_props_dirty.swap(false, Ordering::AcqRel);
        let entries = collect_sessions(&manager, &mut order_counter);
        let raw_sessions: Vec<RawSession> = entries.iter().map(|e| e.raw.clone()).collect();
        let chosen_idx = select_best_session(&raw_sessions, filter, last_active_app.as_deref())
            .and_then(|chosen| {
                entries
                    .iter()
                    .position(|e| e.raw.updated_order == chosen.updated_order)
            });

        let snapshot = chosen_idx.map(|idx| {
            let entry = &entries[idx];
            if entry.raw.status == PlaybackStatus::Playing {
                last_active_app = Some(entry.raw.app_id.clone());
            }

            let track_key = (
                entry.raw.app_id.clone(),
                entry.raw.title.clone(),
                entry.raw.artist.clone(),
                entry.raw.album.clone(),
            );
            let has_thumb = entry.thumbnail.is_some();

            let (cover, cover_hash, accent) = if !should_fetch_thumbnail(
                cached_art.as_ref(),
                &track_key,
                has_thumb,
                props_dirty,
            ) {
                match &cached_art {
                    Some(c) if c.track_key == track_key => (c.cover.clone(), c.hash, c.accent),
                    _ => (None, 0, DEFAULT_ADAPTIVE_ACCENT),
                }
            } else {
                let fetched = entry
                    .thumbnail
                    .as_ref()
                    .and_then(read_thumbnail_bytes);
                let (cover, hash, accent) = match fetched {
                    Some(bytes) => {
                        let h = hash_bytes(&bytes);
                        if let Some(c) = &cached_art
                            && c.cover.is_some()
                            && c.hash == h
                        {
                            (c.cover.clone(), c.hash, c.accent)
                        } else if let Some(img) = decode_image_bytes_wic(&bytes) {
                            let cropped = crop_letterbox(&img);
                            let acc = extract_accent_color(&cropped);
                            (Some(Arc::new(cropped)), h, acc)
                        } else {
                            (None, 0, DEFAULT_ADAPTIVE_ACCENT)
                        }
                    }
                    None => (None, 0, DEFAULT_ADAPTIVE_ACCENT),
                };

                cached_art = Some(CachedArt {
                    track_key,
                    hash,
                    cover: cover.clone(),
                    accent,
                });
                (cover, hash, accent)
            };

            let normalized_title = normalize_title(&entry.raw.title);
            let prev_tl = last_emitted.as_ref().and_then(|o| o.as_ref()).map(|m| {
                (
                    m.app_id.as_str(),
                    m.title.as_str(),
                    m.timeline.position_ms,
                    m.status,
                    m.timeline.last_updated_unix_ms,
                )
            });
            let mut timeline = entry.raw.timeline;
            timeline.last_updated_unix_ms = resolve_timeline_timestamp(
                entry.raw_universal_time,
                prev_tl,
                (
                    entry.raw.app_id.as_str(),
                    normalized_title.as_str(),
                    timeline.position_ms,
                    entry.raw.status,
                ),
                now_unix_ms(),
            );

            MediaSnapshot {
                app_id: entry.raw.app_id.clone(),
                status: entry.raw.status,
                title: normalized_title,
                artist: entry.raw.artist.trim().to_string(),
                album: entry.raw.album.trim().to_string(),
                timeline,
                cover,
                cover_hash,
                accent,
            }
        });

        let should_send = force_emit
            || last_emitted
                .as_ref()
                .is_none_or(|prev| prev != &snapshot);
        if should_send {
            last_emitted = Some(snapshot.clone());
            if snap_tx.send(snapshot).is_err() {
                break;
            }
            notify_ui(notify_hwnd);
        }

        signal.wait_timeout(RECONCILE_INTERVAL);
    }

    for reg in registrations.drain(..) {
        reg.detach();
    }
    if sessions_token != 0 {
        let _ = manager.RemoveSessionsChanged(sessions_token);
    }
    if current_token != 0 {
        let _ = manager.RemoveCurrentSessionChanged(current_token);
    }
}

fn should_fetch_thumbnail(
    cached: Option<&CachedArt>,
    track_key: &(String, String, String, String),
    has_thumbnail: bool,
    media_props_dirty: bool,
) -> bool {
    if !has_thumbnail {
        return false;
    }
    match cached {
        None => true,
        Some(c) => c.track_key != *track_key || c.cover.is_none() || media_props_dirty,
    }
}

fn resolve_timeline_timestamp(
    universal_time: i64,
    prev: Option<(&str, &str, u64, PlaybackStatus, i64)>,
    current: (&str, &str, u64, PlaybackStatus),
    now_ms: i64,
) -> i64 {
    if universal_time > FILETIME_UNIX_EPOCH_TICKS {
        return (universal_time - FILETIME_UNIX_EPOCH_TICKS) / 10_000;
    }
    if let Some((p_app, p_title, p_pos, p_status, p_ts)) = prev
        && p_app == current.0
        && p_title == current.1
        && p_pos == current.2
        && p_status == current.3
    {
        return p_ts;
    }
    now_ms
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wic_decoder_rejects_corrupt_bytes_and_decodes_valid_bmp() {
        let _com = ComMtaGuard::init();
        assert!(decode_image_bytes_wic(b"not an image").is_none());
        assert!(decode_image_bytes_wic(&[]).is_none());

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

    #[test]
    fn art_cache_reloads_on_late_thumbnail_and_media_props_dirty() {
        let key = ("Spotify.exe".into(), "Track".into(), "Artist".into(), "Album".into());
        let cached_none = CachedArt {
            track_key: key.clone(),
            hash: 0,
            cover: None,
            accent: DEFAULT_ADAPTIVE_ACCENT,
        };
        // Late-arriving thumbnail with same track_key must trigger fetch
        assert!(should_fetch_thumbnail(Some(&cached_none), &key, true, false));

        let cached_some = CachedArt {
            track_key: key.clone(),
            hash: 1234,
            cover: Some(Arc::new(RgbaImage { width: 1, height: 1, pixels: vec![0, 0, 0, 255] })),
            accent: DEFAULT_ADAPTIVE_ACCENT,
        };
        // Pure timeline/playback tick with cover already cached skips stream read
        assert!(!should_fetch_thumbnail(Some(&cached_some), &key, true, false));
        // MediaPropertiesChanged dirty flag re-checks thumbnail bytes even for same metadata
        assert!(should_fetch_thumbnail(Some(&cached_some), &key, true, true));
    }

    #[test]
    fn unset_last_updated_time_preserves_previous_timestamp_without_poll_churn() {
        let prev = Some(("Spotify.exe", "Track", 10_000u64, PlaybackStatus::Playing, 100_000i64));
        let same = ("Spotify.exe", "Track", 10_000u64, PlaybackStatus::Playing);
        assert_eq!(resolve_timeline_timestamp(0, prev, same, 102_000), 100_000);

        let moved = ("Spotify.exe", "Track", 14_000u64, PlaybackStatus::Playing);
        assert_eq!(resolve_timeline_timestamp(0, prev, moved, 104_000), 104_000);
    }
}
