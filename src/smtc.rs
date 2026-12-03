use crate::artwork::{
    DEFAULT_ADAPTIVE_ACCENT, RgbaImage, crop_letterbox, extract_accent_color, hash_bytes,
};
use crate::config::{Rgb, SourceFilter};
use crate::fallback::{
    FallbackTracker, SpotifyPrefStatus, enumerate_media_windows, inspect_spotify_smtc_pref,
    parse_media_window, query_active_audio_exes,
};
use crate::media::{
    MediaSnapshot, MediaTimeline, PlaybackStatus, RawSession, SessionSource, app_family,
    normalize_title, select_best_session,
};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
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
use windows::core::{IUnknown, Interface, RuntimeType};
use windows_future::{AsyncOperationCompletedHandler, AsyncStatus, IAsyncOperation};

pub const WM_APP_MEDIA_UPDATE: u32 = 0x8000 + 1;

const FILETIME_UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;
const MAX_THUMBNAIL_BYTES: u64 = 16 * 1024 * 1024;
const MAX_IMAGE_DIM: u32 = 4096;
const RECONCILE_INTERVAL: Duration = Duration::from_secs(1);
const ASYNC_OP_TIMEOUT: Duration = Duration::from_millis(1_500);
const CHANGING_GRACE: Duration = Duration::from_millis(2_500);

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
            .expect("smtc-worker iş parçacığı başlatılamadı");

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

fn await_op_timeout<T: RuntimeType + 'static>(
    op: &IAsyncOperation<T>,
    timeout: Duration,
) -> Option<T> {
    match op.Status().ok()? {
        AsyncStatus::Completed => return op.GetResults().ok(),
        AsyncStatus::Canceled | AsyncStatus::Error => return None,
        _ => {}
    }

    let pair = Arc::new((Mutex::new(false), Condvar::new()));
    let pair_cb = Arc::clone(&pair);
    let handler = AsyncOperationCompletedHandler::<T>::new(move |_, _| {
        if let Ok(mut done) = pair_cb.0.lock() {
            *done = true;
            pair_cb.1.notify_all();
        }
        Ok(())
    });

    if op.SetCompleted(&handler).is_err() {
        return match op.Status() {
            Ok(AsyncStatus::Completed) => op.GetResults().ok(),
            _ => None,
        };
    }

    if let Ok(AsyncStatus::Completed) = op.Status() {
        return op.GetResults().ok();
    }

    let (lock, cv) = &*pair;
    if let Ok(guard) = lock.lock() {
        let Ok((guard, wait_res)) = cv.wait_timeout_while(guard, timeout, |done| !*done) else {
            return None;
        };
        if !*guard && wait_res.timed_out() {
            if let Ok(AsyncStatus::Completed) = op.Status() {
                return op.GetResults().ok();
            }
            let _ = op.Cancel();
            return None;
        }
    }

    op.GetResults().ok()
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

struct SessionRecencyEntry {
    status: PlaybackStatus,
    title: String,
    raw_universal_time: i64,
    seq: u64,
}

#[derive(Default)]
struct SessionRecencyTracker {
    entries: HashMap<String, SessionRecencyEntry>,
}

impl SessionRecencyTracker {
    fn record(
        &mut self,
        key: &str,
        status: PlaybackStatus,
        title: &str,
        raw_universal_time: i64,
        shared_seq: &mut u64,
    ) -> u64 {
        let seq = match self.entries.get(key) {
            None => {
                if status == PlaybackStatus::Playing {
                    *shared_seq += 1;
                    *shared_seq
                } else {
                    0
                }
            }
            Some(prev) => {
                let became_playing =
                    status == PlaybackStatus::Playing && prev.status != PlaybackStatus::Playing;
                let title_changed = status == PlaybackStatus::Playing && prev.title != title;
                let timeline_advanced = status == PlaybackStatus::Playing
                    && raw_universal_time > 0
                    && raw_universal_time > prev.raw_universal_time;
                if became_playing || title_changed || timeline_advanced {
                    *shared_seq += 1;
                    *shared_seq
                } else {
                    prev.seq
                }
            }
        };

        self.entries.insert(
            key.to_string(),
            SessionRecencyEntry {
                status,
                title: title.to_string(),
                raw_universal_time,
                seq,
            },
        );
        seq
    }

    fn retain(&mut self, seen_keys: &HashSet<String>) {
        self.entries.retain(|k, _| seen_keys.contains(k));
    }
}

struct LastPlayingMeta {
    app_family: String,
    title: String,
    artist: String,
    album: String,
    seen_at: Instant,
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
) -> (PlaybackStatus, bool) {
    match status {
        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing => {
            (PlaybackStatus::Playing, false)
        }
        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused => {
            (PlaybackStatus::Paused, false)
        }
        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Changing => {
            (PlaybackStatus::Stopped, true)
        }
        _ => (PlaybackStatus::Stopped, false),
    }
}

fn read_thumbnail_bytes(thumb: &IRandomAccessStreamReference) -> Option<Vec<u8>> {
    let stream_op = thumb.OpenReadAsync().ok()?;
    let stream = await_op_timeout(&stream_op, ASYNC_OP_TIMEOUT)?;
    let Ok(size) = stream.Size() else {
        let _ = stream.Close();
        return None;
    };
    if size == 0 || size > MAX_THUMBNAIL_BYTES {
        let _ = stream.Close();
        return None;
    }
    let Ok(input) = stream.GetInputStreamAt(0) else {
        let _ = stream.Close();
        return None;
    };
    let Ok(reader) = DataReader::CreateDataReader(&input) else {
        let _ = stream.Close();
        return None;
    };
    let Some(loaded) = reader
        .LoadAsync(size as u32)
        .ok()
        .and_then(|op| await_op_timeout(&op, ASYNC_OP_TIMEOUT))
    else {
        let _ = reader.Close();
        let _ = stream.Close();
        return None;
    };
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
    raw_title_non_empty: bool,
}

fn session_signature(manager: &GlobalSystemMediaTransportControlsSessionManager) -> Vec<String> {
    let Ok(list) = manager.GetSessions() else {
        return Vec::new();
    };
    let count = list.Size().unwrap_or(0);
    let mut sig = Vec::with_capacity(count as usize);
    for idx in 0..count {
        if let Ok(s) = list.GetAt(idx) {
            let app = s
                .SourceAppUserModelId()
                .map(|h| h.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            sig.push(app);
        }
    }
    sig
}

fn collect_sessions(
    manager: &GlobalSystemMediaTransportControlsSessionManager,
    active_audio_families: &HashSet<String>,
    recency: &mut SessionRecencyTracker,
    shared_seq: &mut u64,
    last_playing_meta: Option<&LastPlayingMeta>,
) -> Vec<SessionEntry> {
    let current_session = manager.GetCurrentSession().ok();
    let current_unk_ptr = current_session
        .as_ref()
        .and_then(|s| s.cast::<IUnknown>().ok())
        .map(|u| u.as_raw() as usize);
    let current_app = current_session
        .as_ref()
        .and_then(|s| s.SourceAppUserModelId().ok())
        .map(|h| h.to_string_lossy());

    let Ok(list) = manager.GetSessions() else {
        recency.retain(&HashSet::new());
        return Vec::new();
    };
    let count = list.Size().unwrap_or(0);

    struct RawCollected {
        session: GlobalSystemMediaTransportControlsSession,
        app_id: String,
        app_lower: String,
        unk_match: bool,
        app_match: bool,
        status: PlaybackStatus,
        is_changing: bool,
        title: String,
        artist: String,
        album: String,
        thumbnail: Option<IRandomAccessStreamReference>,
        timeline: MediaTimeline,
        raw_universal_time: i64,
        raw_title_non_empty: bool,
    }

    let mut collected = Vec::with_capacity(count as usize);
    let mut app_counts: HashMap<String, usize> = HashMap::new();
    let mut current_app_match_count = 0usize;

    for idx in 0..count {
        let Ok(session) = list.GetAt(idx) else {
            continue;
        };
        let app_id = session
            .SourceAppUserModelId()
            .map(|h| h.to_string_lossy())
            .unwrap_or_default();
        let app_lower = app_id.to_ascii_lowercase();
        *app_counts.entry(app_lower.clone()).or_insert(0) += 1;

        let unk_match = current_unk_ptr.is_some_and(|cp| {
            session
                .cast::<IUnknown>()
                .ok()
                .is_some_and(|u| (u.as_raw() as usize) == cp)
        });
        let app_match = current_app
            .as_deref()
            .is_some_and(|cur| cur.eq_ignore_ascii_case(&app_id));
        if app_match {
            current_app_match_count += 1;
        }

        let Ok(pb) = session.GetPlaybackInfo() else {
            continue;
        };
        let (mut status, is_changing) = pb
            .PlaybackStatus()
            .map(map_playback_status)
            .unwrap_or((PlaybackStatus::Stopped, false));
        let playback_rate = pb
            .PlaybackRate()
            .ok()
            .and_then(|r| r.Value().ok())
            .unwrap_or(1.0);

        let props = session
            .TryGetMediaPropertiesAsync()
            .ok()
            .and_then(|op| await_op_timeout(&op, ASYNC_OP_TIMEOUT));
        let (mut title, mut artist, mut album, thumbnail) = match props {
            Some(p) => (
                p.Title().map(|h| h.to_string_lossy()).unwrap_or_default(),
                p.Artist().map(|h| h.to_string_lossy()).unwrap_or_default(),
                p.AlbumTitle().map(|h| h.to_string_lossy()).unwrap_or_default(),
                p.Thumbnail().ok(),
            ),
            None => (String::new(), String::new(), String::new(), None),
        };
        let raw_title_non_empty = !title.trim().is_empty();

        if is_changing {
            if raw_title_non_empty {
                status = PlaybackStatus::Playing;
            } else if let Some(prev) = last_playing_meta
                && prev.app_family == app_family(&app_id)
                && prev.seen_at.elapsed() <= CHANGING_GRACE
            {
                status = PlaybackStatus::Playing;
                title = prev.title.clone();
                artist = prev.artist.clone();
                album = prev.album.clone();
            }
        }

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

        collected.push(RawCollected {
            session,
            app_id,
            app_lower,
            unk_match,
            app_match,
            status,
            is_changing,
            title,
            artist,
            album,
            thumbnail,
            timeline,
            raw_universal_time,
            raw_title_non_empty,
        });
    }

    let any_unk_match = collected.iter().any(|c| c.unk_match);
    let current_title = if !any_unk_match && current_app_match_count > 1 {
        current_session.as_ref().and_then(|cs| {
            cs.TryGetMediaPropertiesAsync()
                .ok()
                .and_then(|op| await_op_timeout(&op, ASYNC_OP_TIMEOUT))
                .and_then(|p| p.Title().ok())
                .map(|h| h.to_string_lossy())
        })
    } else {
        None
    };

    let mut seen_keys = HashSet::with_capacity(collected.len());
    let mut out = Vec::with_capacity(collected.len());

    for (idx, item) in collected.into_iter().enumerate() {
        let is_current = if any_unk_match {
            item.unk_match
        } else if current_app_match_count <= 1 {
            item.app_match
        } else {
            item.app_match
                && current_title
                    .as_deref()
                    .is_some_and(|ct| ct == item.title)
        };

        let dup_count = app_counts.get(&item.app_lower).copied().unwrap_or(1);
        let recency_key = if dup_count <= 1 {
            item.app_lower
        } else {
            let trimmed = item.title.trim();
            if trimmed.is_empty() {
                format!("{}#{idx}", item.app_lower)
            } else {
                format!("{}#{}", item.app_lower, trimmed)
            }
        };
        let updated_order = recency.record(
            &recency_key,
            item.status,
            &item.title,
            item.raw_universal_time,
            shared_seq,
        );
        seen_keys.insert(recency_key);

        let fam = app_family(&item.app_id);
        let has_active_audio = !fam.is_empty() && active_audio_families.contains(&fam);
        let _ = item.session;

        out.push(SessionEntry {
            raw: RawSession {
                app_id: item.app_id,
                is_current,
                status: item.status,
                title: item.title,
                artist: item.artist,
                album: item.album,
                timeline: item.timeline,
                updated_order,
                source: SessionSource::Smtc,
                has_active_audio,
                is_changing: item.is_changing,
            },
            raw_universal_time: item.raw_universal_time,
            thumbnail: item.thumbnail,
            raw_title_non_empty: item.raw_title_non_empty,
        });
    }

    recency.retain(&seen_keys);
    out
}

fn attach_all_sessions(
    manager: &GlobalSystemMediaTransportControlsSessionManager,
    signal: &Arc<WakeSignal>,
    media_props_dirty: &Arc<AtomicBool>,
    registrations: &mut Vec<SessionRegistration>,
) -> Vec<String> {
    for reg in registrations.drain(..) {
        reg.detach();
    }
    let mut sig = Vec::new();
    if let Ok(list) = manager.GetSessions() {
        let count = list.Size().unwrap_or(0);
        for idx in 0..count {
            if let Ok(session) = list.GetAt(idx) {
                let app = session
                    .SourceAppUserModelId()
                    .map(|h| h.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_default();
                sig.push(app);
                registrations.push(SessionRegistration::attach(
                    session,
                    signal,
                    media_props_dirty,
                ));
            }
        }
    }
    sig
}

struct ManagerState {
    manager: GlobalSystemMediaTransportControlsSessionManager,
    sessions_token: i64,
    current_token: i64,
    sessions_dirty: Arc<Mutex<bool>>,
    registrations: Vec<SessionRegistration>,
    attached_sig: Vec<String>,
}

impl ManagerState {
    fn try_acquire(signal: &Arc<WakeSignal>, media_props_dirty: &Arc<AtomicBool>) -> Option<Self> {
        let op = GlobalSystemMediaTransportControlsSessionManager::RequestAsync().ok()?;
        let manager = await_op_timeout(&op, ASYNC_OP_TIMEOUT)?;

        let sessions_dirty = Arc::new(Mutex::new(true));
        let sig_sess = Arc::clone(signal);
        let dirty_sess = Arc::clone(&sessions_dirty);
        let mpd_sess = Arc::clone(media_props_dirty);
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

        let sig_cur = Arc::clone(signal);
        let mpd_cur = Arc::clone(media_props_dirty);
        let current_token = manager
            .CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
                mpd_cur.store(true, Ordering::Release);
                sig_cur.notify();
                Ok(())
            }))
            .unwrap_or(0);

        Some(Self {
            manager,
            sessions_token,
            current_token,
            sessions_dirty,
            registrations: Vec::new(),
            attached_sig: Vec::new(),
        })
    }

    fn sync_registrations(
        &mut self,
        signal: &Arc<WakeSignal>,
        media_props_dirty: &Arc<AtomicBool>,
    ) {
        let flag_dirty = self
            .sessions_dirty
            .lock()
            .map(|mut g| {
                let was = *g;
                *g = false;
                was
            })
            .unwrap_or(false);
        let current_sig = session_signature(&self.manager);
        if flag_dirty || current_sig != self.attached_sig {
            self.attached_sig = attach_all_sessions(
                &self.manager,
                signal,
                media_props_dirty,
                &mut self.registrations,
            );
        }
    }

    fn cleanup(&mut self) {
        for reg in self.registrations.drain(..) {
            reg.detach();
        }
        if self.sessions_token != 0 {
            let _ = self.manager.RemoveSessionsChanged(self.sessions_token);
            self.sessions_token = 0;
        }
        if self.current_token != 0 {
            let _ = self.manager.RemoveCurrentSessionChanged(self.current_token);
            self.current_token = 0;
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

fn resolve_fetched_thumbnail(
    cached: Option<&CachedArt>,
    track_key: &(String, String, String, String),
    fetched: Option<Vec<u8>>,
) -> (Option<Arc<RgbaImage>>, u64, Rgb) {
    match fetched {
        Some(bytes) => {
            let h = hash_bytes(&bytes);
            if let Some(c) = cached
                && c.cover.is_some()
                && c.hash == h
            {
                (c.cover.clone(), c.hash, c.accent)
            } else if let Some(img) = decode_image_bytes_wic(&bytes) {
                let cropped = crop_letterbox(&img);
                let acc = extract_accent_color(&cropped);
                (Some(Arc::new(cropped)), h, acc)
            } else if let Some(c) = cached
                && c.track_key == *track_key
                && c.cover.is_some()
            {
                (c.cover.clone(), c.hash, c.accent)
            } else {
                (None, 0, DEFAULT_ADAPTIVE_ACCENT)
            }
        }
        None => {
            if let Some(c) = cached
                && c.track_key == *track_key
                && c.cover.is_some()
            {
                (c.cover.clone(), c.hash, c.accent)
            } else {
                (None, 0, DEFAULT_ADAPTIVE_ACCENT)
            }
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

    let media_props_dirty = Arc::new(AtomicBool::new(true));
    let mut mgr_state = ManagerState::try_acquire(&signal, &media_props_dirty);
    let mut recency = SessionRecencyTracker::default();
    let mut fallback_tracker = FallbackTracker::new();
    let mut shared_seq = 0u64;

    let mut cached_art: Option<CachedArt> = None;
    let mut last_active_app: Option<String> = None;
    let mut last_playing_meta: Option<LastPlayingMeta> = None;
    let mut last_emitted: Option<Option<MediaSnapshot>> = None;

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
                    if let Some(ms) = mgr_state.as_mut() {
                        ms.cleanup();
                    }
                    return;
                }
            }
        }

        if mgr_state.is_none() {
            mgr_state = ManagerState::try_acquire(&signal, &media_props_dirty);
        }

        let props_dirty = media_props_dirty.swap(false, Ordering::AcqRel);

        let active_audio_exes = query_active_audio_exes();
        let active_audio_families: HashSet<String> = active_audio_exes
            .iter()
            .map(|e| app_family(e))
            .filter(|f| !f.is_empty())
            .collect();

        let mut entries = if let Some(ms) = mgr_state.as_mut() {
            ms.sync_registrations(&signal, &media_props_dirty);
            collect_sessions(
                &ms.manager,
                &active_audio_families,
                &mut recency,
                &mut shared_seq,
                last_playing_meta.as_ref(),
            )
        } else {
            Vec::new()
        };

        let covered_smtc_families: HashSet<String> = entries
            .iter()
            .filter(|e| {
                e.raw.status == PlaybackStatus::Playing
                    || (e.raw.status == PlaybackStatus::Paused && !e.raw.title.trim().is_empty())
            })
            .map(|e| app_family(&e.raw.app_id))
            .filter(|f| !f.is_empty())
            .collect();

        let (windows, running_families) = enumerate_media_windows();
        let fallback_sessions = fallback_tracker.collect_from_observations(
            &windows,
            &active_audio_exes,
            &covered_smtc_families,
            &running_families,
            &mut shared_seq,
        );
        for fb in fallback_sessions {
            let raw_title_non_empty = !fb.title.trim().is_empty();
            entries.push(SessionEntry {
                raw: fb,
                raw_universal_time: 0,
                thumbnail: None,
                raw_title_non_empty,
            });
        }

        let raw_sessions: Vec<RawSession> = entries.iter().map(|e| e.raw.clone()).collect();
        let chosen_idx = select_best_session(&raw_sessions, filter, last_active_app.as_deref())
            .and_then(|chosen| {
                entries.iter().position(|e| {
                    e.raw.updated_order == chosen.updated_order
                        && e.raw.source == chosen.source
                        && e.raw.app_id == chosen.app_id
                        && e.raw.title == chosen.title
                })
            });

        let snapshot = chosen_idx.map(|idx| {
            let entry = &entries[idx];
            if entry.raw.status == PlaybackStatus::Playing {
                last_active_app = Some(entry.raw.app_id.clone());
                if entry.raw_title_non_empty {
                    last_playing_meta = Some(LastPlayingMeta {
                        app_family: app_family(&entry.raw.app_id),
                        title: entry.raw.title.clone(),
                        artist: entry.raw.artist.clone(),
                        album: entry.raw.album.clone(),
                        seen_at: Instant::now(),
                    });
                }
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
                let fetched = entry.thumbnail.as_ref().and_then(read_thumbnail_bytes);
                let (cover, hash, accent) =
                    resolve_fetched_thumbnail(cached_art.as_ref(), &track_key, fetched);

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

    if let Some(ms) = mgr_state.as_mut() {
        ms.cleanup();
    }
}

pub fn run_diagnostics(filter: SourceFilter) -> String {
    let _com = ComMtaGuard::init();
    let mut out = String::new();

    let _ = writeln!(out, "=== Spotify SMTC Tercihi ===");
    match inspect_spotify_smtc_pref() {
        SpotifyPrefStatus::Enabled => {
            let _ = writeln!(out, "durum=Etkin (ui.system_media_controls_enabled=true)");
        }
        SpotifyPrefStatus::Disabled(path) => {
            let _ = writeln!(
                out,
                "durum=DEVRE DIŞI (ui.system_media_controls_enabled=false -> {})",
                path.display()
            );
        }
        SpotifyPrefStatus::NotConfigured => {
            let _ = writeln!(out, "durum=Yapılandırılmamış (Spotify varsayılanı kullanılıyor)");
        }
    }

    let active_audio_exes = query_active_audio_exes();
    let active_audio_families: HashSet<String> = active_audio_exes
        .iter()
        .map(|e| app_family(e))
        .filter(|f| !f.is_empty())
        .collect();

    let mut audio_sorted: Vec<&String> = active_audio_exes.iter().collect();
    audio_sorted.sort_unstable();
    let _ = writeln!(out, "\n=== WASAPI Aktif Ses Uygulamaları ({}) ===", audio_sorted.len());
    for exe in audio_sorted {
        let _ = writeln!(out, "  - {exe} (aile={})", app_family(exe));
    }

    let mut recency = SessionRecencyTracker::default();
    let mut fallback = FallbackTracker::new();
    let mut seq = 0u64;

    let smtc_entries = match GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
        .ok()
        .and_then(|op| await_op_timeout(&op, ASYNC_OP_TIMEOUT))
    {
        Some(manager) => {
            let cur = manager
                .GetCurrentSession()
                .ok()
                .and_then(|s| s.SourceAppUserModelId().ok())
                .map(|h| h.to_string_lossy())
                .unwrap_or_else(|| "<yok>".to_string());
            let entries = collect_sessions(
                &manager,
                &active_audio_families,
                &mut recency,
                &mut seq,
                None,
            );
            let _ = writeln!(out, "\n=== Windows SMTC Oturumları ({}, geçerli={cur}) ===", entries.len());
            for (i, e) in entries.iter().enumerate() {
                let _ = writeln!(
                    out,
                    "  [{i}] uygulama='{}' aile={} durum={:?} gecerli={} ses={} kapak={} baslik='{}' sanatci='{}' konum={}ms/{}ms",
                    e.raw.app_id,
                    app_family(&e.raw.app_id),
                    e.raw.status,
                    e.raw.is_current,
                    e.raw.has_active_audio,
                    e.thumbnail.is_some(),
                    e.raw.title,
                    e.raw.artist,
                    e.raw.timeline.position_ms,
                    e.raw.timeline.end_ms
                );
            }
            entries
        }
        None => {
            let _ = writeln!(out, "\n=== Windows SMTC Oturumları (kullanılamıyor / zaman aşımı) ===");
            Vec::new()
        }
    };

    let covered_smtc_families: HashSet<String> = smtc_entries
        .iter()
        .filter(|e| {
            e.raw.status == PlaybackStatus::Playing
                || (e.raw.status == PlaybackStatus::Paused && !e.raw.title.trim().is_empty())
        })
        .map(|e| app_family(&e.raw.app_id))
        .filter(|f| !f.is_empty())
        .collect();

    let (windows, running_families) = enumerate_media_windows();
    let _ = writeln!(
        out,
        "\n=== Pencere Yedeği Adayları (pencere={}, calisan_aile={}) ===",
        windows.len(),
        running_families.len()
    );
    for w in &windows {
        let exe_lower = w.exe_name.to_ascii_lowercase();
        let fam = app_family(&w.exe_name);
        let has_audio =
            active_audio_exes.contains(&exe_lower) || active_audio_families.contains(&fam);
        if let Some(parsed) = parse_media_window(w, has_audio) {
            let _ = writeln!(
                out,
                "  [EŞLEŞME] exe='{}' gorunur={} ses={} sanatci='{}' baslik='{}'",
                w.exe_name, w.visible, has_audio, parsed.artist, parsed.title
            );
        }
    }

    let mut all_raws: Vec<RawSession> = smtc_entries.into_iter().map(|e| e.raw).collect();
    let fb_sessions = fallback.collect_from_observations(
        &windows,
        &active_audio_exes,
        &covered_smtc_families,
        &running_families,
        &mut seq,
    );
    all_raws.extend(fb_sessions);

    let _ = writeln!(out, "\n=== Seçim Sonucu (filtre={filter:?}) ===");
    match select_best_session(&all_raws, filter, None) {
        Some(best) => {
            let _ = writeln!(
                out,
                "seçilen: kaynak={:?} uygulama='{}' durum={:?} ses={} sanatci='{}' baslik='{}'",
                best.source,
                best.app_id,
                best.status,
                best.has_active_audio,
                best.artist,
                best.title
            );
        }
        None => {
            let _ = writeln!(out, "seçilen: <yok>");
        }
    }

    out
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
        let ut_ms = (universal_time - FILETIME_UNIX_EPOCH_TICKS) / 10_000;
        if let Some((p_app, p_title, p_pos, p_status, p_ts)) = prev
            && p_app == current.0
            && p_title == current.1
            && p_pos == current.2
        {
            if p_status == PlaybackStatus::Paused
                && current.3 == PlaybackStatus::Playing
                && (ut_ms <= p_ts || ut_ms < now_ms - 1_500)
            {
                return now_ms;
            }
            if p_status == PlaybackStatus::Playing
                && current.3 == PlaybackStatus::Playing
                && ut_ms < p_ts
            {
                return p_ts;
            }
        }
        return ut_ms;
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
        let decoded = decode_image_bytes_wic(&bmp).expect("geçerli 1x1 BMP çözümlenebilmeli");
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
        assert!(should_fetch_thumbnail(Some(&cached_none), &key, true, false));

        let cached_some = CachedArt {
            track_key: key.clone(),
            hash: 1234,
            cover: Some(Arc::new(RgbaImage { width: 1, height: 1, pixels: vec![0, 0, 0, 255] })),
            accent: DEFAULT_ADAPTIVE_ACCENT,
        };
        assert!(!should_fetch_thumbnail(Some(&cached_some), &key, true, false));
        assert!(should_fetch_thumbnail(Some(&cached_some), &key, true, true));
    }

    #[test]
    fn transient_thumbnail_read_failure_preserves_existing_cached_cover_for_same_track() {
        let key = ("Spotify.exe".into(), "Track".into(), "Artist".into(), "Album".into());
        let cover = Arc::new(RgbaImage { width: 2, height: 2, pixels: vec![255; 16] });
        let accent = Rgb::new(220, 120, 80);
        let cached = CachedArt {
            track_key: key.clone(),
            hash: 999,
            cover: Some(Arc::clone(&cover)),
            accent,
        };

        let (res_cover, res_hash, res_acc) =
            resolve_fetched_thumbnail(Some(&cached), &key, None);
        assert!(res_cover.is_some());
        assert_eq!(res_hash, 999);
        assert_eq!(res_acc, accent);

        let other_key = ("Spotify.exe".into(), "Next".into(), "Artist".into(), "Album".into());
        let (other_cover, other_hash, _) =
            resolve_fetched_thumbnail(Some(&cached), &other_key, None);
        assert!(other_cover.is_none());
        assert_eq!(other_hash, 0);
    }

    #[test]
    fn unset_last_updated_time_preserves_previous_timestamp_without_poll_churn() {
        let prev = Some(("Spotify.exe", "Track", 10_000u64, PlaybackStatus::Playing, 100_000i64));
        let same = ("Spotify.exe", "Track", 10_000u64, PlaybackStatus::Playing);
        assert_eq!(resolve_timeline_timestamp(0, prev, same, 102_000), 100_000);

        let moved = ("Spotify.exe", "Track", 14_000u64, PlaybackStatus::Playing);
        assert_eq!(resolve_timeline_timestamp(0, prev, moved, 104_000), 104_000);
    }

    #[test]
    fn stale_universal_time_on_pause_to_play_resume_anchors_to_now_ms() {
        let ut_ms = 90_000i64;
        let stale_ticks = FILETIME_UNIX_EPOCH_TICKS + ut_ms * 10_000;
        let prev_paused = Some(("Spotify.exe", "Track", 30_000u64, PlaybackStatus::Paused, 100_000i64));
        let resumed = ("Spotify.exe", "Track", 30_000u64, PlaybackStatus::Playing);

        let ts1 = resolve_timeline_timestamp(stale_ticks, prev_paused, resumed, 160_000);
        assert_eq!(ts1, 160_000);

        // Playing sırasında aynı bayat ut_ms değeriyle sonraki yoklamada 90_000'a geri düşmemeli, 160_000 korunmalı
        let prev_playing = Some(("Spotify.exe", "Track", 30_000u64, PlaybackStatus::Playing, ts1));
        let ts2 = resolve_timeline_timestamp(stale_ticks, prev_playing, resumed, 161_000);
        assert_eq!(ts2, 160_000);
    }

    #[test]
    fn recency_tracker_prefers_newly_started_playing_session_regardless_of_list_order() {
        let mut tracker = SessionRecencyTracker::default();
        let mut seq = 0u64;

        // Adım 1: 0. indekste Chrome çalıyor, 1. indekste Spotify duraklatılmış
        let c1 = tracker.record("chrome.exe", PlaybackStatus::Playing, "Video", 100, &mut seq);
        let s1 = tracker.record("spotify.exe", PlaybackStatus::Paused, "Song", 50, &mut seq);
        assert!(c1 > s1);

        // Adım 2: Spotify çalmaya devam ediyor (hâlâ 1. indekste); Chrome'u geçmeli
        let c2 = tracker.record("chrome.exe", PlaybackStatus::Playing, "Video", 100, &mut seq);
        let s2 = tracker.record("spotify.exe", PlaybackStatus::Playing, "Song", 50, &mut seq);
        assert_eq!(c2, c1);
        assert!(s2 > c2);
    }
}
