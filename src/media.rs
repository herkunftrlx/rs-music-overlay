use crate::artwork::RgbaImage;
use crate::config::{Rgb, SourceFilter};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackStatus {
    Playing,
    Paused,
    Stopped,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SessionSource {
    #[default]
    Smtc,
    WindowFallback,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MediaTimeline {
    pub start_ms: u64,
    pub position_ms: u64,
    pub end_ms: u64,
    pub last_updated_unix_ms: i64,
    pub playback_rate: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RawSession {
    pub app_id: String,
    pub is_current: bool,
    pub status: PlaybackStatus,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub timeline: MediaTimeline,
    pub updated_order: u64,
    pub source: SessionSource,
    pub has_active_audio: bool,
    pub is_changing: bool,
}

#[derive(Clone, Debug)]
pub struct MediaSnapshot {
    pub app_id: String,
    pub status: PlaybackStatus,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub timeline: MediaTimeline,
    pub cover: Option<Arc<RgbaImage>>,
    pub cover_hash: u64,
    pub accent: Rgb,
}

impl PartialEq for MediaSnapshot {
    fn eq(&self, other: &Self) -> bool {
        self.app_id == other.app_id
            && self.status == other.status
            && self.title == other.title
            && self.artist == other.artist
            && self.album == other.album
            && self.timeline == other.timeline
            && self.cover.is_some() == other.cover.is_some()
            && self.cover_hash == other.cover_hash
            && self.accent == other.accent
    }
}

pub fn app_family(app_id: &str) -> String {
    let lower = app_id.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return String::new();
    }

    let file_part = lower.rsplit(['\\', '/']).next().unwrap_or(&lower);
    let base = file_part.split('!').next().unwrap_or(file_part);
    let stem = base.strip_suffix(".exe").unwrap_or(base).trim();

    if lower.contains("spotify") {
        return "spotify".to_string();
    }
    if lower.contains("youtube music")
        || lower.contains("youtube_music")
        || lower.contains("pear-desktop")
    {
        return "youtube_music_desktop".to_string();
    }
    if lower.contains("applemusic")
        || lower.contains("apple music")
        || lower.contains("appleinc.applemusic")
    {
        return "applemusic".to_string();
    }
    if lower.contains("yandexmusic") || lower.contains("yandex music") {
        return "yandexmusic".to_string();
    }
    if lower.contains("musicbee") {
        return "musicbee".to_string();
    }
    if lower.contains("chrome") {
        return "chrome".to_string();
    }
    if lower.contains("msedge") || lower.contains("microsoftedge") {
        return "msedge".to_string();
    }
    if lower.contains("firefox") || lower.contains("308046b0af4a39cb") {
        return "firefox".to_string();
    }
    if stem == "zen" || lower.contains("zen browser") || lower.contains("zen-browser") {
        return "zen".to_string();
    }
    if lower.contains("brave") {
        return "brave".to_string();
    }
    if lower.contains("opera") {
        return "opera".to_string();
    }
    if lower.contains("vivaldi") {
        return "vivaldi".to_string();
    }
    if stem == "arc" || lower.contains("thebrowsercompany.arc") {
        return "arc".to_string();
    }
    if stem == "vlc" || lower.contains("videolan.vlc") {
        return "vlc".to_string();
    }
    if lower.contains("potplayer") {
        return "potplayer".to_string();
    }
    if lower.contains("mpc-hc") {
        return "mpc-hc".to_string();
    }
    if lower.contains("mpc-be") {
        return "mpc-be".to_string();
    }
    if stem == "mpv" || stem == "mpv.net" || lower.contains("mpv.exe") {
        return "mpv".to_string();
    }
    if lower.contains("foobar2000") {
        return "foobar2000".to_string();
    }
    if lower.contains("aimp") {
        return "aimp".to_string();
    }
    if lower.contains("winamp") {
        return "winamp".to_string();
    }
    if lower.contains("wmplayer")
        || lower.contains("microsoft.zunemusic")
        || lower.contains("windows media player")
    {
        return "wmplayer".to_string();
    }
    if lower.contains("tidal") {
        return "tidal".to_string();
    }
    if lower.contains("deezer") {
        return "deezer".to_string();
    }
    if lower.contains("audacious") {
        return "audacious".to_string();
    }
    if lower.contains("strawberry") {
        return "strawberry".to_string();
    }
    if lower.contains("dopamine") {
        return "dopamine".to_string();
    }

    stem.to_string()
}

fn matches_filter(app_id: &str, filter: SourceFilter) -> bool {
    match filter {
        SourceFilter::AllMedia => true,
        SourceFilter::SpotifyOnly => app_id.to_ascii_lowercase().contains("spotify"),
    }
}

fn is_eligible(session: &RawSession, filter: SourceFilter) -> bool {
    if !matches_filter(&session.app_id, filter) {
        return false;
    }
    if session.status == PlaybackStatus::Stopped
        && !(session.is_changing && !session.title.trim().is_empty())
    {
        return false;
    }
    if session.title.trim().is_empty() && session.status != PlaybackStatus::Playing {
        return false;
    }
    true
}

fn source_rank(source: SessionSource) -> u8 {
    match source {
        SessionSource::Smtc => 1,
        SessionSource::WindowFallback => 0,
    }
}

pub fn select_best_session<'a>(
    sessions: &'a [RawSession],
    filter: SourceFilter,
    last_active_app: Option<&str>,
) -> Option<&'a RawSession> {
    let eligible: Vec<&RawSession> = sessions
        .iter()
        .filter(|s| is_eligible(s, filter))
        .collect();

    if let Some(s) = eligible
        .iter()
        .copied()
        .filter(|s| s.status == PlaybackStatus::Playing && s.has_active_audio && s.is_current)
        .max_by_key(|s| (source_rank(s.source), s.updated_order))
    {
        return Some(s);
    }

    if let Some(s) = eligible
        .iter()
        .copied()
        .filter(|s| s.status == PlaybackStatus::Playing && s.has_active_audio)
        .max_by_key(|s| (s.updated_order, source_rank(s.source)))
    {
        return Some(s);
    }

    if let Some(s) = eligible
        .iter()
        .copied()
        .filter(|s| s.status == PlaybackStatus::Playing && s.is_current)
        .max_by_key(|s| (source_rank(s.source), s.updated_order))
    {
        return Some(s);
    }

    if let Some(s) = eligible
        .iter()
        .copied()
        .filter(|s| s.status == PlaybackStatus::Playing)
        .max_by_key(|s| (s.updated_order, source_rank(s.source)))
    {
        return Some(s);
    }

    if let Some(last_app) = last_active_app {
        let last_fam = app_family(last_app);
        if let Some(s) = eligible
            .iter()
            .copied()
            .filter(|s| {
                s.status == PlaybackStatus::Paused
                    && (s.app_id.eq_ignore_ascii_case(last_app)
                        || (!last_fam.is_empty() && app_family(&s.app_id) == last_fam))
            })
            .max_by_key(|s| (source_rank(s.source), s.updated_order))
        {
            return Some(s);
        }
    }

    if let Some(s) = eligible
        .iter()
        .copied()
        .filter(|s| s.status == PlaybackStatus::Paused && s.is_current)
        .max_by_key(|s| (source_rank(s.source), s.updated_order))
    {
        return Some(s);
    }

    if let Some(s) = eligible
        .iter()
        .copied()
        .filter(|s| s.status == PlaybackStatus::Paused && !s.title.trim().is_empty())
        .max_by_key(|s| (source_rank(s.source), s.updated_order))
    {
        return Some(s);
    }

    eligible
        .iter()
        .copied()
        .filter(|s| s.is_changing && !s.title.trim().is_empty())
        .max_by_key(|s| (source_rank(s.source), s.updated_order))
}

pub fn normalize_title(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        "Bilinmeyen Parça".to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn extrapolate_position_ms(
    timeline: &MediaTimeline,
    status: PlaybackStatus,
    now_unix_ms: i64,
) -> Option<(u64, u64)> {
    if timeline.end_ms <= timeline.start_ms {
        return None;
    }
    let duration = timeline.end_ms - timeline.start_ms;
    let base_pos = timeline.position_ms.saturating_sub(timeline.start_ms);

    let effective = match status {
        PlaybackStatus::Playing => {
            let rate = if timeline.playback_rate.is_finite() && timeline.playback_rate > 0.0 {
                timeline.playback_rate.clamp(0.0, 4.0)
            } else {
                1.0
            };
            let elapsed_ms = now_unix_ms.saturating_sub(timeline.last_updated_unix_ms).max(0) as f64;
            let delta = (elapsed_ms * rate).round() as u64;
            base_pos.saturating_add(delta).min(duration)
        }
        PlaybackStatus::Paused | PlaybackStatus::Stopped => base_pos.min(duration),
    };

    Some((effective, duration))
}

pub fn format_timestamp_ms(ms: u64) -> String {
    let total_secs = ms / 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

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
            source: SessionSource::Smtc,
            has_active_audio: false,
            is_changing: false,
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
    fn active_audio_playing_session_beats_muted_current_and_prefers_recency_and_smtc() {
        let mut muted_current = session("chrome.exe", true, PlaybackStatus::Playing, "Muted Tab", 10);
        muted_current.has_active_audio = false;

        let mut audible = session("Spotify.exe", false, PlaybackStatus::Playing, "Audible Track", 5);
        audible.has_active_audio = true;

        let muted_and_audible = [muted_current, audible];
        let best = select_best_session(&muted_and_audible, SourceFilter::AllMedia, None).unwrap();
        assert_eq!(best.app_id, "Spotify.exe");

        // Ses çıkışı olan çalan oturumlar arasında dizi indeksinden bağımsız olarak yüksek updated_order kazanır
        let mut older = session("chrome.exe", false, PlaybackStatus::Playing, "Old Video", 10);
        older.has_active_audio = true;
        let mut newer = session("Spotify.exe", false, PlaybackStatus::Playing, "New Song", 11);
        newer.has_active_audio = true;
        let pair_recent = [newer, older];
        let best_recent = select_best_session(&pair_recent, SourceFilter::AllMedia, None).unwrap();
        assert_eq!(best_recent.title, "New Song");

        // Aynı güncellik ve aktif ses durumunda -> SMTC, WindowFallback'i geçer
        let mut fb = session("Spotify.exe", true, PlaybackStatus::Playing, "Fallback Track", 20);
        fb.has_active_audio = true;
        fb.source = SessionSource::WindowFallback;
        let mut smtc = session("Spotify.exe", true, PlaybackStatus::Playing, "SMTC Track", 20);
        smtc.has_active_audio = true;
        smtc.source = SessionSource::Smtc;
        let pair_source = [fb, smtc];
        let best_source = select_best_session(&pair_source, SourceFilter::AllMedia, None).unwrap();
        assert_eq!(best_source.source, SessionSource::Smtc);
    }

    #[test]
    fn paused_cold_start_picks_non_current_paused_session_and_rejects_stopped() {
        let paused_non_current = session("Spotify.exe", false, PlaybackStatus::Paused, "Paused Track", 4);
        let stopped = session("chrome.exe", true, PlaybackStatus::Stopped, "Stopped Tab", 9);

        let paused_and_stopped = [stopped, paused_non_current];
        let best = select_best_session(&paused_and_stopped, SourceFilter::AllMedia, None).unwrap();
        assert_eq!(best.app_id, "Spotify.exe");
        assert_eq!(best.title, "Paused Track");

        // Başlığı boş olmayan Changing oturumu seçilebilir kalır
        let mut changing = session("Spotify.exe", true, PlaybackStatus::Stopped, "Next Song", 8);
        changing.is_changing = true;
        let only_changing = [changing];
        let best_changing = select_best_session(&only_changing, SourceFilter::AllMedia, None).unwrap();
        assert_eq!(best_changing.title, "Next Song");
    }

    #[test]
    fn app_family_normalizes_exe_paths_and_uwp_aumids() {
        assert_eq!(app_family(r"C:\Users\user\AppData\Roaming\Spotify\Spotify.exe"), "spotify");
        assert_eq!(app_family("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"), "spotify");
        assert_eq!(app_family("308046B0AF4A39CB"), "firefox");
        assert_eq!(app_family("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"), "wmplayer");
        assert_eq!(app_family("YouTube Music Desktop App.exe"), "youtube_music_desktop");
        assert_eq!(app_family("potplayermini64.exe"), "potplayer");
        assert_eq!(app_family("mpc-hc64.exe"), "mpc-hc");
        assert_eq!(app_family("chrome.exe"), "chrome");
        assert_eq!(app_family("zen.exe"), "zen");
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
        assert_eq!(extrapolate_position_ms(&tl, PlaybackStatus::Playing, 990_000), Some((39_327, 297_520)));
        assert_eq!(extrapolate_position_ms(&tl, PlaybackStatus::Playing, 2_000_000), Some((297_520, 297_520)));
        let live = MediaTimeline { start_ms: 0, position_ms: 1000, end_ms: 0, last_updated_unix_ms: 1_000_000, playback_rate: 1.0 };
        assert_eq!(extrapolate_position_ms(&live, PlaybackStatus::Playing, 1_005_000), None);
    }

    #[test]
    fn formats_timestamps_cleanly() {
        assert_eq!(format_timestamp_ms(0), "0:00");
        assert_eq!(format_timestamp_ms(84_000), "1:24");
        assert_eq!(format_timestamp_ms(3_661_000), "1:01:01");
    }

    #[test]
    fn media_snapshot_eq_uses_cover_hash_not_pixel_scan() {
        let img_a = Arc::new(RgbaImage { width: 1, height: 1, pixels: vec![10, 20, 30, 255] });
        let img_b = Arc::new(RgbaImage { width: 1, height: 1, pixels: vec![99, 88, 77, 255] });
        let base = MediaSnapshot {
            app_id: "Spotify.exe".into(),
            status: PlaybackStatus::Playing,
            title: "Track".into(),
            artist: "Artist".into(),
            album: "Album".into(),
            timeline: MediaTimeline::default(),
            cover: Some(img_a),
            cover_hash: 42,
            accent: Rgb::new(100, 120, 140),
        };
        let mut same_hash = base.clone();
        same_hash.cover = Some(img_b);
        // Özel PartialEq piksel taraması yapmadan yalnızca cover_hash ve cover.is_some() alanlarını karşılaştırır
        assert_eq!(base, same_hash);

        let mut diff_hash = base.clone();
        diff_hash.cover_hash = 43;
        assert_ne!(base, diff_hash);
    }
}
