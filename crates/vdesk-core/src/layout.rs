use crate::animation::{AnimationTarget, BarAnimation};
use crate::config::{ActiveColor, BarStyle, Config, RgbColor};
use crate::model::WorkspaceId;
use crate::model::{DesktopInfo, DesktopSnapshot};

pub const OUTER_PADDING_X: f32 = 8.0;
pub const MIN_HIT_WIDTH: f32 = 22.0;
pub const HIT_VERTICAL_INSET: f32 = 4.0;
pub const DOT_DIAMETER: f32 = 8.0;
pub const PILL_WIDTH: f32 = 18.0;
pub const PILL_HEIGHT: f32 = 8.0;
pub const PILL_RADIUS: f32 = 4.0;
pub const NUMBER_FONT_SIZE: f32 = 12.0;
pub const NUMBER_PILL_HEIGHT: f32 = 22.0;
pub const NUMBER_PILL_MIN_WIDTH: f32 = 22.0;
pub const NUMBER_PILL_RADIUS: f32 = 6.0;
pub const NUMBER_OCCUPIED_DOT_DIAMETER: f32 = 3.0;
pub const NAME_PILL_HEIGHT: f32 = 22.0;
pub const NAME_MAX_WIDTH: f32 = 96.0;
pub const NAME_PADDING_X: f32 = 8.0;

pub const OPACITY_ACTIVE: f32 = 1.0;
pub const OPACITY_OCCUPIED: f32 = 0.82;
pub const OPACITY_EMPTY: f32 = 0.34;
pub const OPACITY_UNIFORM_INACTIVE: f32 = 0.56;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskbarTheme {
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RgbaColor {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl RgbaColor {
    pub const fn from_u8(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a,
        }
    }

    pub const fn with_alpha(self, a: f32) -> Self {
        Self { a, ..self }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub active_fill: RgbaColor,
    pub inactive_fill: RgbaColor,
    pub active_text: RgbaColor,
    pub inactive_text: RgbaColor,
    pub hover_wash: RgbaColor,
}

pub fn resolve_palette(
    theme: TaskbarTheme,
    active_color: ActiveColor,
    windows_accent: Option<RgbColor>,
) -> Palette {
    let neutral = match theme {
        TaskbarTheme::Dark => RgbColor::new(0xD8, 0xD8, 0xD8),
        TaskbarTheme::Light => RgbColor::new(0x1F, 0x1F, 0x1F),
    };
    let hover_wash = match theme {
        TaskbarTheme::Dark => RgbaColor::from_u8(255, 255, 255, 0.08),
        TaskbarTheme::Light => RgbaColor::from_u8(0, 0, 0, 0.07),
    };

    let active_rgb = match active_color {
        ActiveColor::Neutral => neutral,
        ActiveColor::Accent => windows_accent.unwrap_or(neutral),
        ActiveColor::Hex(rgb) => rgb,
    };

    let active_fill = RgbaColor::from_u8(active_rgb.r, active_rgb.g, active_rgb.b, 1.0);
    let inactive_fill = RgbaColor::from_u8(neutral.r, neutral.g, neutral.b, 1.0);

    // Choose readable foreground text inside the active badge based on relative luminance.
    let luminance = 0.2126 * active_fill.r + 0.7152 * active_fill.g + 0.0722 * active_fill.b;
    let active_text = if luminance > 0.55 {
        RgbaColor::from_u8(0x14, 0x14, 0x14, 1.0)
    } else {
        RgbaColor::from_u8(0xFA, 0xFA, 0xFA, 1.0)
    };

    Palette {
        active_fill,
        inactive_fill,
        active_text,
        inactive_text: inactive_fill,
        hover_wash,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RectDip {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl RectDip {
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.width && py >= self.y && py <= self.y + self.height
    }

    pub fn center_x(&self) -> f32 {
        self.x + self.width * 0.5
    }

    pub fn center_y(&self) -> f32 {
        self.y + self.height * 0.5
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayoutItem {
    pub desktop_id: WorkspaceId,
    pub desktop_index: usize,
    pub label: String,
    pub is_active: bool,
    pub is_occupied: bool,
    pub visual_rect: RectDip,
    pub hit_rect: RectDip,
    pub opacity: f32,
    pub corner_radius: f32,
    pub show_occupied_subdot: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BarLayout {
    pub width_dip: f32,
    pub height_dip: f32,
    pub items: Vec<LayoutItem>,
}

impl BarLayout {
    pub fn pixel_size(&self, dpi: u32) -> (i32, i32) {
        (
            dip_to_px(self.width_dip, dpi).max(1),
            dip_to_px(self.height_dip, dpi).max(1),
        )
    }

    pub fn hit_test(&self, x_dip: f32, y_dip: f32) -> Option<usize> {
        let mut best: Option<(usize, f32)> = None;
        for item in &self.items {
            if item.hit_rect.contains(x_dip, y_dip) {
                let dist = (x_dip - item.visual_rect.center_x()).abs();
                if best.map(|(_, d)| dist < d).unwrap_or(true) {
                    best = Some((item.desktop_index, dist));
                }
            }
        }
        best.map(|(index, _)| index)
    }

    pub fn hit_test_px(&self, x_px: f32, y_px: f32, dpi: u32) -> Option<usize> {
        self.hit_test(px_to_dip(x_px, dpi), px_to_dip(y_px, dpi))
    }
}

pub fn dip_to_px(dip: f32, dpi: u32) -> i32 {
    let scale = (dpi.max(96) as f32) / 96.0;
    (dip * scale).round() as i32
}

pub fn px_to_dip(px: f32, dpi: u32) -> f32 {
    let scale = (dpi.max(96) as f32) / 96.0;
    px / scale
}

pub struct LayoutOptions<'a> {
    pub bar_height_dip: f32,
    pub animation: Option<&'a BarAnimation>,
    pub measure_text_dip: Option<&'a dyn Fn(&str) -> f32>,
}

impl<'a> LayoutOptions<'a> {
    pub fn new(bar_height_dip: f32) -> Self {
        Self {
            bar_height_dip,
            animation: None,
            measure_text_dip: None,
        }
    }
}

pub fn estimate_text_width_dip(text: &str) -> f32 {
    text.chars().count() as f32 * 7.0
}

pub fn truncate_with_ellipsis<F>(text: &str, max_width_dip: f32, measure: F) -> String
where
    F: Fn(&str) -> f32,
{
    if measure(text) <= max_width_dip {
        return text.to_owned();
    }
    let ellipsis = "\u{2026}";
    let ellipsis_w = measure(ellipsis);
    if ellipsis_w >= max_width_dip {
        return ellipsis.to_owned();
    }

    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let mut candidate: String = chars[..mid].iter().collect();
        candidate.push('\u{2026}');
        if measure(&candidate) <= max_width_dip {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let mut out: String = chars[..lo].iter().collect();
    out.push('\u{2026}');
    out
}

pub fn target_opacity(desktop: &DesktopInfo, show_occupied_indicators: bool) -> f32 {
    if desktop.is_active {
        OPACITY_ACTIVE
    } else if show_occupied_indicators {
        if desktop.is_occupied {
            OPACITY_OCCUPIED
        } else {
            OPACITY_EMPTY
        }
    } else {
        OPACITY_UNIFORM_INACTIVE
    }
}

pub fn build_animation_targets(
    snapshot: &DesktopSnapshot,
    config: &Config,
) -> Vec<AnimationTarget> {
    let visible = snapshot.visible_desktops(config.show_empty_desktops);
    visible
        .into_iter()
        .map(|d| {
            let width_dip = match config.style {
                BarStyle::Dots => {
                    if d.is_active {
                        PILL_WIDTH
                    } else {
                        DOT_DIAMETER
                    }
                }
                BarStyle::Numbers => NUMBER_PILL_MIN_WIDTH,
                BarStyle::Names => NAME_MAX_WIDTH,
            };
            AnimationTarget {
                desktop_id: d.id.clone(),
                width_dip,
                opacity: target_opacity(d, config.show_occupied_indicators),
            }
        })
        .collect()
}

pub fn compute_layout(
    snapshot: &DesktopSnapshot,
    config: &Config,
    options: &LayoutOptions<'_>,
) -> BarLayout {
    let height_dip = options.bar_height_dip.max(16.0);
    let visible = snapshot.visible_desktops(config.show_empty_desktops);
    if visible.is_empty() {
        return BarLayout {
            width_dip: OUTER_PADDING_X * 2.0 + DOT_DIAMETER,
            height_dip,
            items: Vec::new(),
        };
    }

    let spacing = config.spacing.dip();
    let measure = |s: &str| match options.measure_text_dip {
        Some(f) => f(s),
        None => estimate_text_width_dip(s),
    };

    let hit_y = HIT_VERTICAL_INSET.min(height_dip * 0.25);
    let hit_h = (height_dip - hit_y * 2.0).max(1.0);

    let mut items = Vec::with_capacity(visible.len());
    let mut cursor_x = OUTER_PADDING_X;

    for (i, desktop) in visible.iter().enumerate() {
        if i > 0 {
            cursor_x += spacing;
        }

        let default_opacity = target_opacity(desktop, config.show_occupied_indicators);

        let (visual_w, visual_h, radius, label, opacity, show_subdot) = match config.style {
            BarStyle::Dots => {
                let target_w = if desktop.is_active {
                    PILL_WIDTH
                } else {
                    DOT_DIAMETER
                };
                let (w, op) = options
                    .animation
                    .and_then(|anim| anim.current(&desktop.id))
                    .unwrap_or((target_w, default_opacity));
                (w, PILL_HEIGHT, PILL_RADIUS, String::new(), op, false)
            }
            BarStyle::Numbers => {
                let label = desktop.index.to_string();
                let text_w = measure(&label);
                let w = (text_w + 12.0).max(NUMBER_PILL_MIN_WIDTH);
                let op = options
                    .animation
                    .and_then(|anim| anim.current(&desktop.id))
                    .map(|(_, o)| o)
                    .unwrap_or(default_opacity);
                let show_subdot =
                    !desktop.is_active && desktop.is_occupied && config.show_occupied_indicators;
                (
                    w,
                    NUMBER_PILL_HEIGHT,
                    NUMBER_PILL_RADIUS,
                    label,
                    op,
                    show_subdot,
                )
            }
            BarStyle::Names => {
                let raw_label = desktop.display_name();
                let inner_max = (NAME_MAX_WIDTH - NAME_PADDING_X * 2.0).max(12.0);
                let label = truncate_with_ellipsis(&raw_label, inner_max, measure);
                let text_w = measure(&label).min(inner_max);
                let w = (text_w + NAME_PADDING_X * 2.0).clamp(MIN_HIT_WIDTH, NAME_MAX_WIDTH);
                let op = options
                    .animation
                    .and_then(|anim| anim.current(&desktop.id))
                    .map(|(_, o)| o)
                    .unwrap_or(default_opacity);
                let show_subdot =
                    !desktop.is_active && desktop.is_occupied && config.show_occupied_indicators;
                (
                    w,
                    NAME_PILL_HEIGHT,
                    NUMBER_PILL_RADIUS,
                    label,
                    op,
                    show_subdot,
                )
            }
        };

        let visual_y = ((height_dip - visual_h) * 0.5).max(0.0);
        let visual_rect = RectDip {
            x: cursor_x,
            y: visual_y,
            width: visual_w,
            height: visual_h,
        };

        items.push(LayoutItem {
            desktop_id: desktop.id.clone(),
            desktop_index: desktop.index,
            label,
            is_active: desktop.is_active,
            is_occupied: desktop.is_occupied,
            visual_rect,
            // Placeholder; computed cleanly across neighbors below.
            hit_rect: RectDip {
                x: cursor_x,
                y: hit_y,
                width: visual_w,
                height: hit_h,
            },
            opacity,
            corner_radius: radius,
            show_occupied_subdot: show_subdot,
        });

        cursor_x += visual_w;
    }

    let total_width = cursor_x + OUTER_PADDING_X;

    // Assign non-overlapping hit targets centered on each visual item, expanding to at least
    // MIN_HIT_WIDTH where neighbor spacing permits and splitting at exact midpoints otherwise.
    let centers: Vec<f32> = items.iter().map(|it| it.visual_rect.center_x()).collect();
    for i in 0..items.len() {
        let half_desired = (items[i].visual_rect.width + 4.0).max(MIN_HIT_WIDTH) * 0.5;
        let mut left = (centers[i] - half_desired).max(0.0);
        let mut right = (centers[i] + half_desired).min(total_width);

        if i > 0 {
            let mid_left = (centers[i - 1] + centers[i]) * 0.5;
            if left < mid_left {
                left = mid_left;
            }
        } else {
            left = left.min(items[i].visual_rect.x);
        }

        if i + 1 < items.len() {
            let mid_right = (centers[i] + centers[i + 1]) * 0.5;
            if right > mid_right {
                right = mid_right;
            }
        } else {
            right = right.max(items[i].visual_rect.x + items[i].visual_rect.width);
        }

        items[i].hit_rect = RectDip {
            x: left,
            y: hit_y,
            width: (right - left).max(1.0),
            height: hit_h,
        };
    }

    BarLayout {
        width_dip: total_width,
        height_dip,
        items,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Spacing;
    use crate::model::BackendMode;

    fn sample_snapshot() -> DesktopSnapshot {
        DesktopSnapshot {
            backend_mode: BackendMode::ComFull,
            windows_build: "26300.10251".into(),
            can_switch: true,
            desktops: vec![
                DesktopInfo {
                    id: WorkspaceId::Native([1; 16]),
                    index: 1,
                    name: Some("Work".into()),
                    is_active: true,
                    is_occupied: true,
                },
                DesktopInfo {
                    id: WorkspaceId::Native([2; 16]),
                    index: 2,
                    name: Some("Very Long Virtual Desktop Name That Exceeds Ninety Six Dip".into()),
                    is_active: false,
                    is_occupied: true,
                },
                DesktopInfo {
                    id: WorkspaceId::Native([3; 16]),
                    index: 3,
                    name: None,
                    is_active: false,
                    is_occupied: false,
                },
            ],
            last_error: None,
        }
    }

    #[test]
    fn dots_layout_dimensions_and_opacity_cues() {
        let snap = sample_snapshot();
        let cfg = Config::default();
        let layout = compute_layout(&snap, &cfg, &LayoutOptions::new(48.0));

        // 8 pad + 18 pill + 10 gap + 8 dot + 10 gap + 8 dot + 8 pad = 70 dip
        assert!((layout.width_dip - 70.0).abs() < 0.01);
        assert_eq!(layout.items.len(), 3);
        assert_eq!(layout.items[0].visual_rect.width, 18.0);
        assert_eq!(layout.items[0].opacity, 1.0);
        assert_eq!(layout.items[1].visual_rect.width, 8.0);
        assert_eq!(layout.items[1].opacity, 0.82);
        assert_eq!(layout.items[2].visual_rect.width, 8.0);
        assert_eq!(layout.items[2].opacity, 0.34);

        // Hit testing across DPI scales
        for dpi in [96u32, 120, 144, 192] {
            let scale = dpi as f32 / 96.0;
            for item in &layout.items {
                let cx = item.visual_rect.center_x() * scale;
                let cy = item.visual_rect.center_y() * scale;
                assert_eq!(layout.hit_test_px(cx, cy, dpi), Some(item.desktop_index));
            }
            // Outside vertical inset returns None
            assert_eq!(layout.hit_test_px(17.0 * scale, 1.0 * scale, dpi), None);
        }
    }

    #[test]
    fn numbers_and_names_styles_and_truncation() {
        let snap = sample_snapshot();

        let num_cfg = Config {
            style: BarStyle::Numbers,
            ..Default::default()
        };
        let num_layout = compute_layout(&snap, &num_cfg, &LayoutOptions::new(48.0));
        assert_eq!(num_layout.items[0].label, "1");
        assert!(!num_layout.items[0].show_occupied_subdot);
        assert!(num_layout.items[1].show_occupied_subdot);
        assert!(!num_layout.items[2].show_occupied_subdot);

        let name_cfg = Config {
            style: BarStyle::Names,
            spacing: Spacing::Relaxed,
            ..Default::default()
        };
        let name_layout = compute_layout(&snap, &name_cfg, &LayoutOptions::new(48.0));
        assert_eq!(name_layout.items[0].label, "Work");
        assert!(name_layout.items[1].label.ends_with('\u{2026}'));
        assert!(name_layout.items[1].visual_rect.width <= NAME_MAX_WIDTH + 0.01);
        assert_eq!(name_layout.items[2].label, "3");
    }

    #[test]
    fn hit_rects_never_overlap_across_spacings() {
        let snap = sample_snapshot();
        for spacing in [Spacing::Compact, Spacing::Regular, Spacing::Relaxed] {
            let cfg = Config {
                spacing,
                ..Default::default()
            };
            let layout = compute_layout(&snap, &cfg, &LayoutOptions::new(48.0));
            for pair in layout.items.windows(2) {
                assert!(
                    pair[0].hit_rect.x + pair[0].hit_rect.width <= pair[1].hit_rect.x + 0.001,
                    "overlap for spacing {:?}",
                    spacing
                );
            }
        }
    }

    #[test]
    fn palette_resolves_dark_light_and_accent() {
        let dark = resolve_palette(TaskbarTheme::Dark, ActiveColor::Neutral, None);
        assert!((dark.active_fill.r - 0xD8 as f32 / 255.0).abs() < 0.001);
        assert!((dark.hover_wash.a - 0.08).abs() < 0.001);

        let light = resolve_palette(TaskbarTheme::Light, ActiveColor::Neutral, None);
        assert!((light.active_fill.r - 0x1F as f32 / 255.0).abs() < 0.001);
        assert!((light.hover_wash.a - 0.07).abs() < 0.001);

        let accent = resolve_palette(
            TaskbarTheme::Dark,
            ActiveColor::Accent,
            Some(RgbColor::new(0x00, 0x78, 0xD4)),
        );
        assert!((accent.active_fill.b - 0xD4 as f32 / 255.0).abs() < 0.001);
    }
}
