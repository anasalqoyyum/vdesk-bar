pub mod animation;
pub mod config;
pub mod ipc;
pub mod layout;
pub mod model;

pub use animation::{AnimationTarget, BarAnimation, ANIMATION_DURATION_MS, ease_out_cubic};
pub use config::{
    ActiveColor, Anchor, BarStyle, Config, ConfigLoadOutcome, ConfigStore, FontPreference,
    MonitorOverride, ResolvedMonitorConfig, RgbColor, Spacing, resolve_config_dir,
    resolve_config_path,
};
pub use ipc::{
    DoctorReport, IpcRequest, IpcResponse, PIPE_NAME, TaskbarHostDiagnostics, decode_line,
    encode_line,
};
pub use layout::{
    BarLayout, DOT_DIAMETER, HIT_VERTICAL_INSET, LayoutItem, LayoutOptions, MIN_HIT_WIDTH,
    NAME_MAX_WIDTH, NUMBER_FONT_SIZE, NUMBER_OCCUPIED_DOT_DIAMETER, NUMBER_PILL_RADIUS,
    OUTER_PADDING_X, PILL_HEIGHT, PILL_RADIUS, PILL_WIDTH, Palette, RectDip, RgbaColor,
    TaskbarTheme, compute_layout, dip_to_px, px_to_dip, resolve_palette, truncate_with_ellipsis,
};
pub use model::{
    BackendMode, DesktopInfo, DesktopSnapshot, format_guid, parse_guid,
};
