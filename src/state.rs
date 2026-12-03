use crate::artwork::{DEFAULT_ADAPTIVE_ACCENT, RgbaImage};
use crate::config::Rgb;
use crate::media::{MediaSnapshot, PlaybackStatus, extrapolate_position_ms};
use std::sync::Arc;

const SHOW_DURATION_MS: u64 = 220;
const SHOW_SLIDE_PX: f32 = 8.0;
const CROSSFADE_DURATION_MS: u64 = 180;
const PAUSE_DIM_TRANSITION_MS: u64 = 180;
const PAUSE_DIM_OPACITY: f32 = 0.65;
const PAUSE_HOLD_BEFORE_HIDE_MS: u64 = 5_000;
const FADE_OUT_DURATION_MS: u64 = 300;
const MARQUEE_INITIAL_HOLD_MS: u64 = 2_000;
const MARQUEE_LOOP_HOLD_MS: u64 = 1_500;
const MARQUEE_SPEED_PX_PER_SEC: f32 = 32.0;
const MARQUEE_GAP_PX: f32 = 48.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RedrawCadence {
    Idle,
    Slow10Hz,
    Active30Hz,
}

#[derive(Clone, Debug)]
pub struct RenderSnapshot {
    pub visible: bool,
    pub opacity: f32,
    pub slide_x: f32,
    pub crossfade: f32,
    pub prev_cover: Option<Arc<RgbaImage>>,
    pub prev_cover_hash: u64,
    pub track_title: String,
    pub artist: String,
    pub status: PlaybackStatus,
    pub cover: Option<Arc<RgbaImage>>,
    pub cover_hash: u64,
    pub accent: Rgb,
    pub progress: Option<(u64, u64)>,
    pub marquee_offset_px: f32,
    pub marquee_active: bool,
    pub eq_phase_rad: f32,
    pub move_mode: bool,
    pub is_placeholder: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum VisibilityPhase {
    Hidden,
    Showing { start_ms: u64, from_opacity: f32 },
    Visible,
    PauseDim { paused_since_ms: u64, from_opacity: f32 },
    FadingOut { start_ms: u64, from_opacity: f32 },
}

pub struct OverlayStateMachine {
    auto_hide_on_pause: bool,
    manual_hidden: bool,
    move_mode: bool,
    scale: f32,
    media: Option<MediaSnapshot>,
    prev_cover: Option<Arc<RgbaImage>>,
    prev_cover_hash: u64,
    crossfade_start_ms: Option<u64>,
    phase: VisibilityPhase,
    last_opacity: f32,
    title_width_px: f32,
    slot_width_px: f32,
    marquee_origin_ms: Option<u64>,
    marquee_scrolling_now: bool,
    last_tick_ms: u64,
    cadence: RedrawCadence,
}

fn ease_out_cubic(t: f32) -> f32 {
    let clamped = t.clamp(0.0, 1.0);
    1.0 - (1.0 - clamped).powi(3)
}

impl OverlayStateMachine {
    pub fn new(auto_hide_on_pause: bool) -> Self {
        Self {
            auto_hide_on_pause,
            manual_hidden: false,
            move_mode: false,
            scale: 1.0,
            media: None,
            prev_cover: None,
            prev_cover_hash: 0,
            crossfade_start_ms: None,
            phase: VisibilityPhase::Hidden,
            last_opacity: 0.0,
            title_width_px: 0.0,
            slot_width_px: 228.0,
            marquee_origin_ms: None,
            marquee_scrolling_now: false,
            last_tick_ms: 0,
            cadence: RedrawCadence::Idle,
        }
    }

    pub fn set_auto_hide(&mut self, enabled: bool, now_ms: u64) {
        self.auto_hide_on_pause = enabled;
        if let Some(media) = &self.media
            && media.status != PlaybackStatus::Playing
        {
            if enabled {
                if matches!(self.phase, VisibilityPhase::Visible | VisibilityPhase::PauseDim { .. }) {
                    self.phase = VisibilityPhase::PauseDim {
                        paused_since_ms: now_ms,
                        from_opacity: self.last_opacity,
                    };
                }
            } else if matches!(self.phase, VisibilityPhase::Hidden | VisibilityPhase::FadingOut { .. })
                && media.status == PlaybackStatus::Paused
            {
                self.phase = VisibilityPhase::PauseDim {
                    paused_since_ms: now_ms,
                    from_opacity: self.last_opacity,
                };
            }
        }
        self.recompute_cadence(now_ms);
    }

    pub fn set_manual_hidden(&mut self, hidden: bool, now_ms: u64) {
        self.manual_hidden = hidden;
        if !hidden
            && let Some(media) = &self.media
            && (media.status == PlaybackStatus::Playing
                || (!self.auto_hide_on_pause && media.status == PlaybackStatus::Paused))
        {
            self.phase = VisibilityPhase::Showing {
                start_ms: now_ms,
                from_opacity: 0.0,
            };
        }
        self.recompute_cadence(now_ms);
    }

    pub fn toggle_manual_hidden(&mut self, now_ms: u64) -> bool {
        let next = !self.manual_hidden;
        self.set_manual_hidden(next, now_ms);
        next
    }

    pub fn is_manual_hidden(&self) -> bool {
        self.manual_hidden
    }

    pub fn set_move_mode(&mut self, active: bool, now_ms: u64) {
        self.move_mode = active;
        if !active
            && self.media.is_none()
        {
            self.phase = VisibilityPhase::Hidden;
            self.last_opacity = 0.0;
        }
        self.recompute_cadence(now_ms);
    }

    pub fn is_move_mode(&self) -> bool {
        self.move_mode
    }

    pub fn set_scale(&mut self, scale: f32) {
        self.scale = scale.clamp(0.5, 3.0);
    }

    pub fn set_title_overflow(&mut self, text_width_px: f32, slot_width_px: f32) {
        let was_overflow = self.title_width_px > self.slot_width_px + 1.0;
        let is_overflow = text_width_px > slot_width_px + 1.0;
        self.title_width_px = text_width_px;
        self.slot_width_px = slot_width_px;
        if is_overflow && !was_overflow && self.marquee_origin_ms.is_none() {
            self.marquee_origin_ms = Some(self.last_tick_ms);
        } else if !is_overflow {
            self.marquee_origin_ms = None;
            self.marquee_scrolling_now = false;
        }
    }

    pub fn on_media_update(&mut self, snapshot: Option<MediaSnapshot>, now_ms: u64) {
        self.last_tick_ms = now_ms;
        match snapshot {
            None => {
                self.media = None;
                self.title_width_px = 0.0;
                self.marquee_origin_ms = None;
                self.marquee_scrolling_now = false;
                if matches!(self.phase, VisibilityPhase::Hidden) {
                    self.last_opacity = 0.0;
                } else {
                    self.phase = VisibilityPhase::FadingOut {
                        start_ms: now_ms,
                        from_opacity: self.last_opacity.max(0.05),
                    };
                }
            }
            Some(new_media) => {
                let title_changed = self
                    .media
                    .as_ref()
                    .is_none_or(|old| old.title != new_media.title);
                let track_changed = title_changed
                    || self.media.as_ref().is_none_or(|old| {
                        old.artist != new_media.artist || old.cover_hash != new_media.cover_hash
                    });

                if title_changed {
                    self.title_width_px = 0.0;
                    self.marquee_origin_ms = Some(now_ms);
                    self.marquee_scrolling_now = false;
                }

                if track_changed
                    && !matches!(self.phase, VisibilityPhase::Hidden)
                    && let Some(old) = &self.media
                {
                    self.prev_cover = old.cover.clone();
                    self.prev_cover_hash = old.cover_hash;
                    self.crossfade_start_ms = Some(now_ms);
                }

                let status = new_media.status;
                self.media = Some(new_media);

                match status {
                    PlaybackStatus::Playing => {
                        if !matches!(self.phase, VisibilityPhase::Visible | VisibilityPhase::Showing { .. }) {
                            self.phase = VisibilityPhase::Showing {
                                start_ms: now_ms,
                                from_opacity: self.last_opacity,
                            };
                        }
                    }
                    PlaybackStatus::Paused | PlaybackStatus::Stopped => {
                        if !matches!(self.phase, VisibilityPhase::Hidden | VisibilityPhase::PauseDim { .. } | VisibilityPhase::FadingOut { .. }) {
                            self.phase = VisibilityPhase::PauseDim {
                                paused_since_ms: now_ms,
                                from_opacity: self.last_opacity.max(PAUSE_DIM_OPACITY),
                            };
                        } else if matches!(self.phase, VisibilityPhase::Hidden | VisibilityPhase::FadingOut { .. })
                            && !self.auto_hide_on_pause
                            && status == PlaybackStatus::Paused
                        {
                            self.phase = VisibilityPhase::PauseDim {
                                paused_since_ms: now_ms,
                                from_opacity: self.last_opacity,
                            };
                        }
                    }
                }
            }
        }
        self.recompute_cadence(now_ms);
    }

    pub fn tick(&mut self, now_ms: u64, now_unix_ms: i64) -> RenderSnapshot {
        self.last_tick_ms = now_ms;

        if self.move_mode {
            self.cadence = if self.media.as_ref().is_some_and(|m| m.status == PlaybackStatus::Playing) {
                RedrawCadence::Slow10Hz
            } else {
                RedrawCadence::Idle
            };
            if let Some(m) = &self.media {
                let progress = extrapolate_position_ms(&m.timeline, m.status, now_unix_ms);
                return RenderSnapshot {
                    visible: true,
                    opacity: 1.0,
                    slide_x: 0.0,
                    crossfade: 1.0,
                    prev_cover: None,
                    prev_cover_hash: 0,
                    track_title: m.title.clone(),
                    artist: m.artist.clone(),
                    status: m.status,
                    cover: m.cover.clone(),
                    cover_hash: m.cover_hash,
                    accent: m.accent,
                    progress,
                    marquee_offset_px: 0.0,
                    marquee_active: false,
                    eq_phase_rad: (now_ms as f32 * 0.006) % std::f32::consts::TAU,
                    move_mode: true,
                    is_placeholder: false,
                };
            }
            return RenderSnapshot {
                visible: true,
                opacity: 1.0,
                slide_x: 0.0,
                crossfade: 1.0,
                prev_cover: None,
                prev_cover_hash: 0,
                track_title: "rs-music-overlay".to_string(),
                artist: "Sürükle • Kilitlemek için Esc / Sağ Tık".to_string(),
                status: PlaybackStatus::Paused,
                cover: None,
                cover_hash: 0,
                accent: DEFAULT_ADAPTIVE_ACCENT,
                progress: None,
                marquee_offset_px: 0.0,
                marquee_active: false,
                eq_phase_rad: 0.0,
                move_mode: true,
                is_placeholder: true,
            };
        }

        if self.manual_hidden {
            self.cadence = RedrawCadence::Idle;
            return self.hidden_snapshot();
        }

        // Görünürlük aşamasını ilerlet
        let (opacity, slide_x) = match self.phase {
            VisibilityPhase::Hidden => (0.0, 0.0),
            VisibilityPhase::Showing { start_ms, from_opacity } => {
                let elapsed = now_ms.saturating_sub(start_ms);
                if elapsed >= SHOW_DURATION_MS {
                    self.phase = VisibilityPhase::Visible;
                    (1.0, 0.0)
                } else {
                    let t = ease_out_cubic(elapsed as f32 / SHOW_DURATION_MS as f32);
                    let op = from_opacity + (1.0 - from_opacity) * t;
                    let sx = SHOW_SLIDE_PX * (1.0 - t);
                    (op, sx)
                }
            }
            VisibilityPhase::Visible => (1.0, 0.0),
            VisibilityPhase::PauseDim { paused_since_ms, from_opacity } => {
                let elapsed = now_ms.saturating_sub(paused_since_ms);
                if self.auto_hide_on_pause && elapsed >= PAUSE_HOLD_BEFORE_HIDE_MS {
                    let fade_start = paused_since_ms.saturating_add(PAUSE_HOLD_BEFORE_HIDE_MS);
                    let fade_elapsed = now_ms.saturating_sub(fade_start);
                    if fade_elapsed >= FADE_OUT_DURATION_MS {
                        self.phase = VisibilityPhase::Hidden;
                        (0.0, 0.0)
                    } else {
                        self.phase = VisibilityPhase::FadingOut {
                            start_ms: fade_start,
                            from_opacity: PAUSE_DIM_OPACITY,
                        };
                        let t = fade_elapsed as f32 / FADE_OUT_DURATION_MS as f32;
                        (PAUSE_DIM_OPACITY * (1.0 - t), 0.0)
                    }
                } else {
                    let t = (elapsed as f32 / PAUSE_DIM_TRANSITION_MS as f32).clamp(0.0, 1.0);
                    let op = from_opacity + (PAUSE_DIM_OPACITY - from_opacity) * t;
                    (op, 0.0)
                }
            }
            VisibilityPhase::FadingOut { start_ms, from_opacity } => {
                let elapsed = now_ms.saturating_sub(start_ms);
                if elapsed >= FADE_OUT_DURATION_MS {
                    self.phase = VisibilityPhase::Hidden;
                    (0.0, 0.0)
                } else {
                    let t = elapsed as f32 / FADE_OUT_DURATION_MS as f32;
                    (from_opacity * (1.0 - t), 0.0)
                }
            }
        };

        self.last_opacity = opacity;
        if matches!(self.phase, VisibilityPhase::Hidden) {
            self.cadence = RedrawCadence::Idle;
            return self.hidden_snapshot();
        }
        if opacity <= 0.001 {
            self.recompute_cadence(now_ms);
            return self.hidden_snapshot();
        }

        // Çapraz geçişi (crossfade) ilerlet
        let crossfade = match self.crossfade_start_ms {
            Some(start) => {
                let elapsed = now_ms.saturating_sub(start);
                if elapsed >= CROSSFADE_DURATION_MS {
                    self.crossfade_start_ms = None;
                    self.prev_cover = None;
                    self.prev_cover_hash = 0;
                    1.0
                } else {
                    ease_out_cubic(elapsed as f32 / CROSSFADE_DURATION_MS as f32)
                }
            }
            None => 1.0,
        };

        // Kayan yazıyı (marquee) ilerlet (render.rs boşluk ve hızıyla ölçekli)
        let overflow = self.title_width_px > self.slot_width_px + 1.0;
        let (marquee_active, marquee_offset_px) = if overflow
            && self.media.as_ref().is_some_and(|m| m.status == PlaybackStatus::Playing)
        {
            let origin = *self.marquee_origin_ms.get_or_insert(now_ms);
            let elapsed = now_ms.saturating_sub(origin);
            if elapsed < MARQUEE_INITIAL_HOLD_MS {
                self.marquee_scrolling_now = false;
                (true, 0.0)
            } else {
                let after_init = (elapsed - MARQUEE_INITIAL_HOLD_MS) as f32;
                let scaled_speed = MARQUEE_SPEED_PX_PER_SEC * self.scale;
                let cycle_px = self.title_width_px + MARQUEE_GAP_PX * self.scale;
                let scroll_ms = (cycle_px / scaled_speed) * 1000.0;
                let period_ms = scroll_ms + MARQUEE_LOOP_HOLD_MS as f32;
                let pos_in_period = after_init % period_ms.max(1.0);
                if pos_in_period < scroll_ms {
                    self.marquee_scrolling_now = true;
                    (true, (pos_in_period / 1000.0) * scaled_speed)
                } else {
                    self.marquee_scrolling_now = false;
                    (true, 0.0)
                }
            }
        } else {
            self.marquee_scrolling_now = false;
            (false, 0.0)
        };

        self.recompute_cadence(now_ms);

        let Some(m) = &self.media else {
            return RenderSnapshot {
                visible: true,
                opacity,
                slide_x,
                crossfade: 1.0,
                prev_cover: None,
                prev_cover_hash: 0,
                track_title: String::new(),
                artist: String::new(),
                status: PlaybackStatus::Stopped,
                cover: None,
                cover_hash: 0,
                accent: DEFAULT_ADAPTIVE_ACCENT,
                progress: None,
                marquee_offset_px: 0.0,
                marquee_active: false,
                eq_phase_rad: 0.0,
                move_mode: false,
                is_placeholder: false,
            };
        };

        let progress = extrapolate_position_ms(&m.timeline, m.status, now_unix_ms);
        let eq_phase_rad = if m.status == PlaybackStatus::Playing {
            (now_ms as f32 * 0.006) % std::f32::consts::TAU
        } else {
            0.0
        };

        RenderSnapshot {
            visible: true,
            opacity,
            slide_x,
            crossfade,
            prev_cover: self.prev_cover.clone(),
            prev_cover_hash: self.prev_cover_hash,
            track_title: m.title.clone(),
            artist: m.artist.clone(),
            status: m.status,
            cover: m.cover.clone(),
            cover_hash: m.cover_hash,
            accent: m.accent,
            progress,
            marquee_offset_px,
            marquee_active,
            eq_phase_rad,
            move_mode: false,
            is_placeholder: false,
        }
    }

    pub fn cadence(&self) -> RedrawCadence {
        self.cadence
    }

    fn recompute_cadence(&mut self, now_ms: u64) {
        if self.move_mode {
            self.cadence = if self.media.as_ref().is_some_and(|m| m.status == PlaybackStatus::Playing) {
                RedrawCadence::Slow10Hz
            } else {
                RedrawCadence::Idle
            };
            return;
        }
        if self.manual_hidden || matches!(self.phase, VisibilityPhase::Hidden) {
            self.cadence = RedrawCadence::Idle;
            return;
        }
        if matches!(self.phase, VisibilityPhase::Showing { .. } | VisibilityPhase::FadingOut { .. })
            || self.crossfade_start_ms.is_some()
            || self.marquee_scrolling_now
        {
            self.cadence = RedrawCadence::Active30Hz;
            return;
        }
        match self.phase {
            VisibilityPhase::Visible => {
                if self.media.as_ref().is_some_and(|m| m.status == PlaybackStatus::Playing) {
                    self.cadence = RedrawCadence::Slow10Hz;
                } else {
                    self.cadence = RedrawCadence::Idle;
                }
            }
            VisibilityPhase::PauseDim { paused_since_ms, .. } => {
                let elapsed = now_ms.saturating_sub(paused_since_ms);
                if elapsed < PAUSE_DIM_TRANSITION_MS {
                    self.cadence = RedrawCadence::Active30Hz;
                } else if self.auto_hide_on_pause {
                    self.cadence = RedrawCadence::Slow10Hz;
                } else {
                    self.cadence = RedrawCadence::Idle;
                }
            }
            _ => {
                self.cadence = RedrawCadence::Idle;
            }
        }
    }

    fn hidden_snapshot(&self) -> RenderSnapshot {
        RenderSnapshot {
            visible: false,
            opacity: 0.0,
            slide_x: 0.0,
            crossfade: 1.0,
            prev_cover: None,
            prev_cover_hash: 0,
            track_title: String::new(),
            artist: String::new(),
            status: PlaybackStatus::Stopped,
            cover: None,
            cover_hash: 0,
            accent: DEFAULT_ADAPTIVE_ACCENT,
            progress: None,
            marquee_offset_px: 0.0,
            marquee_active: false,
            eq_phase_rad: 0.0,
            move_mode: false,
            is_placeholder: false,
        }
    }
}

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
            timeline: MediaTimeline {
                start_ms: 0,
                position_ms: 10_000,
                end_ms: 100_000,
                last_updated_unix_ms: 1_000,
                playback_rate: 1.0,
            },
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
    fn tick_at_same_ms_as_show_preserves_active30hz_timer() {
        let mut sm = OverlayStateMachine::new(true);
        sm.on_media_update(Some(snap("Montagem Lunar Diamante", PlaybackStatus::Playing)), 1000);
        // Aynı milisaniyedeki anlık çizim, animasyon zamanlayıcısını ASLA kapatmamalı
        let _ = sm.tick(1000, 1000);
        assert_eq!(sm.cadence(), RedrawCadence::Active30Hz);
        let next = sm.tick(1033, 1033);
        assert!(next.visible && next.opacity > 0.0);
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

    #[test]
    fn marquee_resets_overflow_on_title_change_and_scales_cycle() {
        let mut sm = OverlayStateMachine::new(true);
        sm.set_scale(1.2);
        sm.on_media_update(Some(snap("Çok Uzun Bir Şarkı İsmi Testi", PlaybackStatus::Playing)), 0);
        let _ = sm.tick(300, 300);
        sm.set_title_overflow(400.0, 273.6);
        // 3000 ms'de (2.0 sn beklemeden 1.0 sn sonra), ölçekli hız 32.0 * 1.2 = 38.4 px/sn olur
        let f_scaled = sm.tick(3000, 3000);
        assert!((f_scaled.marquee_offset_px - 38.4).abs() < 0.5);

        // Kısa bir başlığa geçildiğinde taşma durumu 0. karede hemen temizlenmeli
        sm.on_media_update(Some(snap("Kısa", PlaybackStatus::Playing)), 3500);
        let f_short = sm.tick(3500, 3500);
        assert!(!f_short.marquee_active);
        assert_eq!(f_short.marquee_offset_px, 0.0);
    }

    #[test]
    fn disabled_auto_hide_rescues_fading_out_when_paused_media_arrives() {
        let mut sm = OverlayStateMachine::new(false);
        sm.on_media_update(Some(snap("Şarkı", PlaybackStatus::Playing)), 0);
        let _ = sm.tick(300, 300);

        // Medya kısa süreliğine kaybolur -> FadingOut aşamasına girer
        sm.on_media_update(None, 500);
        let mid_fade = sm.tick(620, 620);
        assert!(mid_fade.visible && mid_fade.opacity > 0.1 && mid_fade.opacity < 1.0);

        // Sönme ortasında duraklatılmış oturum gelirse gizlenmek yerine PauseDim'e kurtarılmalı
        sm.on_media_update(Some(snap("Şarkı", PlaybackStatus::Paused)), 650);
        let settled = sm.tick(1000, 1000);
        assert!(settled.visible);
        assert!((settled.opacity - PAUSE_DIM_OPACITY).abs() < 0.05);
    }
}
