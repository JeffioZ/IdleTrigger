//! CandyKit v3.0 Mineral Cobalt design tokens mapped onto `cpui::Theme`,
//! with synchronized palette interpolation and Decelerate motion curves.

use cpui::{Color, FontSet, FontSpec, Locale, Motion, Theme};

// ---- 6-Step Typography Scale (Spec §2.2) -----------------------------------
pub const FS_PAGE: f32 = 18.0;
pub const FS_CARD: f32 = 13.5;
pub const FS_BODY: f32 = 13.0;
pub const FS_CTRL: f32 = 12.0;
pub const FS_SUB: f32 = 11.5;
pub const FS_META: f32 = 11.0;

// ---- 6-Step Concentric Radius Tokens (Spec §2.3) ---------------------------
pub const R_CARD: f32 = 14.0;
pub const R_SHEET_CARD: f32 = 12.0;
pub const R_MENU: f32 = 10.0;
pub const R_CTRL: f32 = 8.0;
pub const R_SM: f32 = 6.0;

// ---- Full Mineral Cobalt Solid Surface Palette (Spec §2.1) -----------------
#[derive(Clone, Copy)]
pub struct CandyPalette {
    pub dark: bool,
    pub l0: Color,
    pub l1: Color,
    pub l2: Color,
    pub l3: Color,
    pub row_hover: Color,
    pub row_active: Color,
    pub menu_hover: Color,
    pub menu_active: Color,
    pub primary: Color,
    pub on_primary: Color,
    pub primary_variant: Color,
    pub primary_container: Color,
    pub on_primary_container: Color,
    pub text1: Color,
    pub text2: Color,
    pub text3: Color,
    pub outline: Color,
    pub outline_hover: Color,
    pub divider: Color,
    pub dim: Color,
    pub success: Color,
    pub success_bg: Color,
    pub warning: Color,
    pub warning_bg: Color,
    pub error: Color,
    pub error_bg: Color,
    pub solar_night: Color,
    pub solar_dawn: Color,
    pub solar_day: Color,
    pub shadow_card: Color,
    pub shadow_l3: Color,
}

impl CandyPalette {
    /// Component-wise synchronized palette interpolation (`0.0 = Light`, `1.0 = Dark`)
    /// so every surface, stroke, ink, and semantic color cross-dissolves in lockstep.
    pub fn lerp(a: &Self, b: &Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        if t <= 0.001 {
            return *a;
        }
        if t >= 0.999 {
            return *b;
        }
        Self {
            dark: t >= 0.5,
            l0: a.l0.mix(b.l0, t),
            l1: a.l1.mix(b.l1, t),
            l2: a.l2.mix(b.l2, t),
            l3: a.l3.mix(b.l3, t),
            row_hover: a.row_hover.mix(b.row_hover, t),
            row_active: a.row_active.mix(b.row_active, t),
            menu_hover: a.menu_hover.mix(b.menu_hover, t),
            menu_active: a.menu_active.mix(b.menu_active, t),
            primary: a.primary.mix(b.primary, t),
            on_primary: a.on_primary.mix(b.on_primary, t),
            primary_variant: a.primary_variant.mix(b.primary_variant, t),
            primary_container: a.primary_container.mix(b.primary_container, t),
            on_primary_container: a.on_primary_container.mix(b.on_primary_container, t),
            text1: a.text1.mix(b.text1, t),
            text2: a.text2.mix(b.text2, t),
            text3: a.text3.mix(b.text3, t),
            outline: a.outline.mix(b.outline, t),
            outline_hover: a.outline_hover.mix(b.outline_hover, t),
            divider: a.divider.mix(b.divider, t),
            dim: a.dim.mix(b.dim, t),
            success: a.success.mix(b.success, t),
            success_bg: a.success_bg.mix(b.success_bg, t),
            warning: a.warning.mix(b.warning, t),
            warning_bg: a.warning_bg.mix(b.warning_bg, t),
            error: a.error.mix(b.error, t),
            error_bg: a.error_bg.mix(b.error_bg, t),
            solar_night: a.solar_night.mix(b.solar_night, t),
            solar_dawn: a.solar_dawn.mix(b.solar_dawn, t),
            solar_day: a.solar_day.mix(b.solar_day, t),
            shadow_card: a.shadow_card.mix(b.shadow_card, t),
            shadow_l3: a.shadow_l3.mix(b.shadow_l3, t),
        }
    }
}

pub const LIGHT: CandyPalette = CandyPalette {
    dark: false,
    l0: Color::hex(0xF4F6F9),
    l1: Color::hex(0xFFFFFF),
    l2: Color::hex(0xEAEFF5),
    l3: Color::hex(0xFFFFFF),
    row_hover: Color::hex(0xF0F4FA),
    row_active: Color::hex(0xE2E9F4),
    menu_hover: Color::hex(0xEAEFF5),
    menu_active: Color::hex(0xDCE4F0),
    primary: Color::hex(0x2558D4),
    on_primary: Color::hex(0xFFFFFF),
    primary_variant: Color::hex(0x1D47B0),
    primary_container: Color::hex(0xE8EFFD),
    on_primary_container: Color::hex(0x1A3E99),
    text1: Color::hex(0x111622),
    text2: Color::hex(0x4E586B),
    text3: Color::hex(0x616D82),
    outline: Color::hex(0xDCE2EC),
    outline_hover: Color::hex(0xC0CADB),
    divider: Color::hex(0xE6EBF2),
    dim: Color::hex(0x0B0F19).alpha(0.28),
    success: Color::hex(0x137A55),
    success_bg: Color::hex(0xE5F5EE),
    warning: Color::hex(0x965405),
    warning_bg: Color::hex(0xFDF3E3),
    error: Color::hex(0xC42B37),
    error_bg: Color::hex(0xFCEBEC),
    solar_night: Color::hex(0xD9E1EE),
    solar_dawn: Color::hex(0xB9CCF5),
    solar_day: Color::hex(0xF2D6A2),
    shadow_card: Color::hex(0x0B0F19).alpha(0.045),
    shadow_l3: Color::hex(0x0B0F19).alpha(0.16),
};

pub const DARK: CandyPalette = CandyPalette {
    dark: true,
    l0: Color::hex(0x0F1115),
    l1: Color::hex(0x171A20),
    l2: Color::hex(0x20242D),
    l3: Color::hex(0x252A34),
    row_hover: Color::hex(0x20242D),
    row_active: Color::hex(0x282E3A),
    menu_hover: Color::hex(0x313847),
    menu_active: Color::hex(0x3B4354),
    primary: Color::hex(0x6B96FF),
    on_primary: Color::hex(0x0B152E),
    primary_variant: Color::hex(0x87AAFF),
    primary_container: Color::hex(0x1C2A4A),
    on_primary_container: Color::hex(0xC7DAFF),
    text1: Color::hex(0xEEF1F6),
    text2: Color::hex(0xA4AEBF),
    text3: Color::hex(0x8993A6),
    outline: Color::hex(0x2D3340),
    outline_hover: Color::hex(0x424B5F),
    divider: Color::hex(0x252B36),
    dim: Color::hex(0x05070B).alpha(0.56),
    success: Color::hex(0x4DD19D),
    success_bg: Color::hex(0x172B26),
    warning: Color::hex(0xF0B44C),
    warning_bg: Color::hex(0x2D2518),
    error: Color::hex(0xF57680),
    error_bg: Color::hex(0x4E2028),
    solar_night: Color::hex(0x232938),
    solar_dawn: Color::hex(0x324675),
    solar_day: Color::hex(0x8A6E3D),
    shadow_card: Color::hex(0x000000).alpha(0.0),
    shadow_l3: Color::hex(0x000000).alpha(0.45),
};

pub fn palette(dark: bool) -> CandyPalette {
    if dark { DARK } else { LIGHT }
}

/// CandyKit unified `Decelerate` curve (`cubic-bezier(0.0, 0.0, 0.2, 1.0)`),
/// collapsing cleanly when Windows reduced motion is active.
pub fn decel(seconds: f32, reduced_motion: bool) -> Motion {
    if reduced_motion {
        Motion::new(0.0)
    } else {
        Motion::new(seconds).cubic_bezier(0.0, 0.0, 0.2, 1.0)
    }
}

/// Maps CandyKit v3.0 tokens directly onto `cpui::Theme`.
/// `motion = 0.15` aligns built-in widgets (`Switch`/`Segmented`/`Hover` = 150ms,
/// `Sheet`/`Dialog`/`Collapsible` = 250ms, theme fade = 300ms) with Spec §5.
pub fn build_cpui_theme(dark: bool, reduced_motion: bool) -> Theme {
    let p = palette(dark);
    let base = if dark { Theme::dark() } else { Theme::light() };
    Theme {
        background: p.l0,
        foreground: p.text1,
        surface: p.l3,
        muted: p.l2,
        muted_foreground: p.text2,
        border: p.outline,
        border_strong: p.outline_hover,
        accent: p.primary,
        accent_hover: if dark {
            Color::hex(0x7DA3FF)
        } else {
            Color::hex(0x1F4EC4)
        },
        accent_active: if dark {
            Color::hex(0x5B88F6)
        } else {
            Color::hex(0x193FA3)
        },
        accent_foreground: p.on_primary,
        secondary: if dark {
            Color::hex(0x2A3140)
        } else {
            Color::hex(0xE2E8F2)
        },
        secondary_foreground: p.text1,
        danger: p.error,
        danger_hover: if dark {
            Color::hex(0xFF8B94)
        } else {
            Color::hex(0xAE232E)
        },
        danger_active: if dark {
            Color::hex(0xE0606A)
        } else {
            Color::hex(0x961D26)
        },
        danger_foreground: Color::hex(0xFFFFFF),
        success: p.success,
        success_foreground: if dark {
            Color::hex(0x0B1F17)
        } else {
            Color::hex(0xFFFFFF)
        },
        warning: p.warning,
        warning_foreground: if dark {
            Color::hex(0x1E1608)
        } else {
            Color::hex(0xFFFFFF)
        },
        ring: p.primary.alpha(if dark { 0.42 } else { 0.34 }),
        shadow: p.shadow_l3,
        scrim: p.dim,
        // `cpui` native Tooltip has no border/shadow; use a calm cool-slate
        // floating surface (#2E3646 light / #3B4457 dark) so it immediately
        // reads as a floating tooltip layer without harsh black/white extremes.
        tooltip: if dark {
            Color::hex(0x3B4457)
        } else {
            Color::hex(0x2E3646)
        },
        tooltip_foreground: Color::hex(0xF4F6FA),
        selection: p.primary.alpha(if dark { 0.36 } else { 0.24 }),
        font_size: FS_BODY,
        font_size_sm: FS_CTRL,
        font_size_heading: FS_PAGE,
        font_size_title: 20.0,
        radius_sm: R_SM,
        radius: R_CTRL,
        radius_lg: R_MENU,
        control_height_sm: 28.0,
        control_height: 30.0,
        control_height_lg: 36.0,
        row_height: 28.0,
        spacing: 8.0,
        motion: if reduced_motion { 0.0 } else { 0.15 },
        disabled_opacity: 0.44,
        ..base
    }
}

/// System-native font stack using direct paths / built-in `cpui-render` tables
/// (never calling `FontSpec::Name`, which triggers a full `C:\Windows\Fonts`
/// directory parse on Windows when file stems like `SegUIVar.ttf` / `msyh.ttc`
/// do not match family names).
pub fn candy_fonts() -> FontSet {
    let mut fonts = FontSet::default();
    let dir = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("windir"))
        .map_or_else(
            || std::path::PathBuf::from(r"C:\Windows"),
            std::path::PathBuf::from,
        )
        .join("Fonts");
    // Prefer Windows 11's variable Segoe UI by exact path (a single `stat`);
    // on Windows 10 it is skipped immediately and falls through to
    // `cpui-render`'s built-in `segoeui.ttf` + `msyh.ttc` + `CascadiaMono.ttf`
    // / `consola.ttf` candidate tables.
    fonts.ui = vec![FontSpec::Path(dir.join("SegUIVar.ttf"))];
    fonts.cjk_language = Some("zh-CN".into());
    fonts
}

/// Built-in `cpui::Locale` configured for 24-hour `HH:MM` clock in both languages.
pub fn candy_locale(chinese: bool) -> Locale {
    let mut locale = if chinese {
        Locale::zh_cn()
    } else {
        Locale::en()
    };
    locale.twelve_hour_clock = false;
    locale
}
