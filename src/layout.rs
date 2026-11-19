use crate::config::ScalePreset;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(self) -> i32 {
        (self.bottom - self.top).max(0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardMetrics {
    pub scale: f32,
    pub card_w: f32,
    pub card_h: f32,
    pub shadow_pad: f32,
    pub window_w: i32,
    pub window_h: i32,
    pub corner_radius: f32,
    pub cover_size: f32,
    pub cover_inset: f32,
    pub cover_radius: f32,
    pub text_x: f32,
    pub text_w: f32,
}

impl CardMetrics {
    pub fn for_scale(scale: ScalePreset) -> Self {
        let s = scale.factor();
        let card_w = (320.0 * s).round();
        let card_h = (76.0 * s).round();
        let shadow_pad = (10.0 * s).round();
        let window_w = (card_w + 2.0 * shadow_pad).round() as i32;
        let window_h = (card_h + 2.0 * shadow_pad).round() as i32;
        let corner_radius = 16.0 * s;
        let cover_size = (56.0 * s).round();
        let cover_inset = (10.0 * s).round();
        let cover_radius = 10.0 * s;
        let text_x = (78.0 * s).round();
        let right_pad = (14.0 * s).round();
        let text_w = (card_w - text_x - right_pad).max(40.0);

        Self {
            scale: s,
            card_w,
            card_h,
            shadow_pad,
            window_w,
            window_h,
            corner_radius,
            cover_size,
            cover_inset,
            cover_radius,
            text_x,
            text_w,
        }
    }
}

pub fn clamp_window_pos(monitor: Rect, window_w: i32, window_h: i32, x: i32, y: i32) -> (i32, i32) {
    let max_x = (monitor.right - window_w).max(monitor.left);
    let max_y = (monitor.bottom - window_h).max(monitor.top);
    (x.clamp(monitor.left, max_x), y.clamp(monitor.top, max_y))
}

pub fn compute_window_pos(monitor: Rect, metrics: CardMetrics, margin_right: i32, margin_top: i32) -> (i32, i32) {
    let pad = metrics.shadow_pad.round() as i32;
    let card_w = metrics.card_w.round() as i32;
    let raw_x = monitor.right - margin_right.max(0) - card_w - pad;
    let raw_y = monitor.top + margin_top.max(0) - pad;
    clamp_window_pos(monitor, metrics.window_w, metrics.window_h, raw_x, raw_y)
}

pub fn window_pos_to_margins(monitor: Rect, metrics: CardMetrics, x: i32, y: i32) -> (i32, i32) {
    let pad = metrics.shadow_pad.round() as i32;
    let card_w = metrics.card_w.round() as i32;
    let (cx, cy) = clamp_window_pos(monitor, metrics.window_w, metrics.window_h, x, y);
    let visual_right = cx + pad + card_w;
    let visual_top = cy + pad;
    let margin_right = (monitor.right - visual_right).max(0);
    let margin_top = (visual_top - monitor.top).max(0);
    (margin_right, margin_top)
}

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
        assert_eq!((x, y), (1570, 10));
    }

    #[test]
    fn clamping_prevents_crossing_onto_left_secondary_monitor() {
        let m = CardMetrics::for_scale(ScalePreset::Medium);
        let (x, y) = clamp_window_pos(PRIMARY_1080P, m.window_w, m.window_h, -500, -40);
        assert_eq!((x, y), (0, 0));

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
