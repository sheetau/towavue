//! Shared UI values. Media pixels and authored subtitle colors are not UI tokens.
use egui::Color32;
use std::sync::RwLock;
use std::sync::atomic::{AtomicU64, Ordering};

/// Colors that follow the selected appearance. Geometry and type metrics stay
/// constant because they do not change between dark and light palettes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub background: Color32,
    pub floating_background: Color32,
    pub surface: Color32,
    pub hover: Color32,
    pub key_active: Color32,
    pub disabled: Color32,
    pub faint: Color32,
    pub muted: Color32,
    pub foreground: Color32,
    pub border: Color32,
    pub track: Color32,
    pub surface_hover: Color32,
}

impl Palette {
    pub const DARK: Self = Self {
        background: Color32::BLACK,
        floating_background: Color32::from_gray(0x09),
        surface: Color32::from_gray(0x12),
        hover: Color32::from_gray(0x16),
        key_active: Color32::from_gray(0x1f),
        disabled: Color32::from_gray(0x2a),
        faint: Color32::from_gray(0x42),
        muted: Color32::from_gray(0x75),
        foreground: Color32::from_gray(0xe0),
        border: Color32::from_gray(0x12),
        track: Color32::from_gray(0x2a),
        surface_hover: Color32::from_gray(0x12),
    };
    pub const LIGHT: Self = Self {
        background: Color32::WHITE,
        floating_background: Color32::from_gray(0xf5),
        surface: Color32::from_gray(0xec),
        hover: Color32::from_gray(0xe0),
        key_active: Color32::from_gray(0xd4),
        disabled: Color32::from_gray(0xbf),
        faint: Color32::from_gray(0xa3),
        muted: Color32::from_gray(0x68),
        foreground: Color32::from_gray(0x22),
        border: Color32::from_gray(0xe4),
        track: Color32::from_gray(0xc9),
        surface_hover: Color32::from_gray(0xec),
    };
    /// Neutral mid-gray surfaces with light text; sits between dark and light.
    pub const GRAY: Self = Self {
        background: Color32::from_gray(0x26),
        floating_background: Color32::from_gray(0x2d),
        surface: Color32::from_gray(0x34),
        hover: Color32::from_gray(0x3d),
        key_active: Color32::from_gray(0x46),
        disabled: Color32::from_gray(0x52),
        faint: Color32::from_gray(0x68),
        muted: Color32::from_gray(0x8f),
        foreground: Color32::from_gray(0xdc),
        border: Color32::from_gray(0x3d),
        track: Color32::from_gray(0x55),
        surface_hover: Color32::from_gray(0x34),
    };
}

static PALETTE: RwLock<Palette> = RwLock::new(Palette::DARK);
static PALETTE_REVISION: AtomicU64 = AtomicU64::new(0);

pub fn palette() -> Palette {
    *PALETTE.read().expect("ui palette lock poisoned")
}

/// Bumped on every palette change so each window can reapply its own style.
pub fn palette_revision() -> u64 {
    PALETTE_REVISION.load(Ordering::Relaxed)
}

pub fn set_palette(palette: Palette) {
    let mut guard = PALETTE.write().expect("ui palette lock poisoned");
    if *guard == palette {
        return;
    }
    *guard = palette;
    drop(guard);
    PALETTE_REVISION.fetch_add(1, Ordering::Relaxed);
}

pub fn background_color() -> Color32 {
    palette().background
}
pub fn floating_background_color() -> Color32 {
    palette().floating_background
}
pub fn surface_color() -> Color32 {
    palette().surface
}
pub fn hover_color() -> Color32 {
    palette().hover
}
pub fn key_active_color() -> Color32 {
    palette().key_active
}
pub fn disabled_color() -> Color32 {
    palette().disabled
}
pub fn faint_color() -> Color32 {
    palette().faint
}
pub fn muted_color() -> Color32 {
    palette().muted
}
pub fn foreground_color() -> Color32 {
    palette().foreground
}
pub fn active_tab_color() -> Color32 {
    surface_color()
}
pub fn border_color() -> Color32 {
    palette().border
}
pub fn track_color() -> Color32 {
    palette().track
}
pub fn surface_hover_color() -> Color32 {
    palette().surface_hover
}

pub const MODAL_BACKDROP: Color32 = Color32::from_black_alpha(102);
pub const TRANSLUCENT_BLACK: Color32 = Color32::from_black_alpha(128);
pub const FILMSTRIP_BACKDROP: Color32 = Color32::from_black_alpha(204);
/// Mid gray behind transparent images; reads on both dark and light palettes.
pub const IMAGE_MATTE: Color32 = Color32::from_gray(0x80);

pub const RADIUS_XS: u8 = 3;
pub const RADIUS_SM: u8 = 6;
pub const TEXT_SM: f32 = 9.0;
pub const TEXT_MD: f32 = 11.0;
pub const TEXT_LG: f32 = 12.0;
pub const ITEM_GAP: f32 = 2.0;
pub const MENU_PADDING: i8 = 3;
pub const PADDING: i8 = 5;
pub const CONTROL_HEIGHT: f32 = 22.0;
pub const ROW_HEIGHT: f32 = 24.0;
pub const ICON_SIZE: f32 = 16.0;
