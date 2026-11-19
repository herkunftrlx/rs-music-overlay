use crate::artwork::RgbaImage;
use crate::config::{Rgb, SourceFilter};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackStatus {
    Playing,
    Paused,
    Stopped,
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
    if session.title.trim().is_empty() && session.status != PlaybackStatus::Playing {
        return false;
    }
    true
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
        .find(|s| s.status == PlaybackStatus::Playing && s.is_current)
    {
        return Some(s);
    }

    if let Some(s) = eligible
        .iter()
        .copied()
        .filter(|s| s.status == PlaybackStatus::Playing)
        .max_by_key(|s| s.updated_order)
    {
        return Some(s);
    }

    if let Some(last_app) = last_active_app
        && let Some(s) = eligible
            .iter()
            .copied()
            .filter(|s| s.status == PlaybackStatus::Paused && s.app_id.eq_ignore_ascii_case(last_app))
            .max_by_key(|s| s.updated_order)
    {
        return Some(s);
    }

    if let Some(s) = eligible
        .iter()
        .copied()
        .find(|s| s.status == PlaybackStatus::Paused && s.is_current)
    {
        return Some(s);
    }

    None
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
        // Custom PartialEq compares cover_hash & cover.is_some(), avoiding pixel-by-pixel scans
        assert_eq!(base, same_hash);

        let mut diff_hash = base.clone();
        diff_hash.cover_hash = 43;
        assert_ne!(base, diff_hash);
    }
}
