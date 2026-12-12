//! Reusable CandyKit v3.0 UI helpers strictly delegating to native `cpui`
//! widgets (`Badge`, `Toggle`, `Button`, `Separator`, `DropdownMenu`, `TimeInput`,
//! `DatePicker`, `Tooltip`), keeping `ui.canvas` ONLY for the Plan A vector logo
//! and 24-hour Solar Timeline where `cpui` has no native equivalent.

use std::hash::Hash;

use cpui::{
    Align, Color, ColorStop, Container, Date, FillRule, Font, FontWeight, GradientShape, IconName,
    Key, LineCap, LineJoin, Path, Rect, Response, Sheet, Side, Sizing, StrokeStyle, Theme, Time,
    Ui,
};

use super::tokens::{
    CandyPalette, FS_BODY, FS_CTRL, FS_META, FS_PAGE, FS_SUB, R_CARD, R_CTRL, R_SHEET_CARD, decel,
};

/// Single non-generic instantiation of `Container::children` so hundreds of
/// call-site closures do not each monomorphize `Container::place` + `Ui::nested`.
#[inline(never)]
fn place_container<'a>(container: Container<'_, 'a>, body: &mut dyn FnMut(&mut Ui<'a>)) {
    container.children(|ui| body(ui));
}

#[inline(never)]
fn place_container_response<'a>(
    container: Container<'_, 'a>,
    body: &mut dyn FnMut(&mut Ui<'a>),
) -> Response {
    container.children_with_response(|ui| body(ui)).1
}

#[inline(never)]
fn place_sheet<'a>(sheet: Sheet<'_, 'a>, body: &mut dyn FnMut(&mut Ui<'a>)) -> bool {
    sheet.children(|ui| body(ui)).is_some()
}

#[inline(never)]
fn place_with_theme<'a>(ui: &mut Ui<'a>, theme: Theme, body: &mut dyn FnMut(&mut Ui<'a>)) {
    ui.with_theme(theme, |ui| body(ui));
}

/// Type-erased `Container::children` / `children_with_response` helpers that
/// prevent per-closure monomorphization bloat in release binaries.
pub trait ContainerDynExt<'a>: Sized {
    fn body(self, f: impl FnOnce(&mut Ui<'a>));
    fn body_with_response(self, f: impl FnOnce(&mut Ui<'a>)) -> Response;
}

impl<'a> ContainerDynExt<'a> for Container<'_, 'a> {
    #[inline]
    fn body(self, f: impl FnOnce(&mut Ui<'a>)) {
        let mut slot = Some(f);
        place_container(self, &mut |ui| {
            if let Some(f) = slot.take() {
                f(ui);
            }
        });
    }

    #[inline]
    fn body_with_response(self, f: impl FnOnce(&mut Ui<'a>)) -> Response {
        let mut slot = Some(f);
        place_container_response(self, &mut |ui| {
            if let Some(f) = slot.take() {
                f(ui);
            }
        })
    }
}

/// Type-erased `Sheet::children` helper so drawer sheets share one modal instantiation.
pub trait SheetDynExt<'a>: Sized {
    fn body(self, f: impl FnOnce(&mut Ui<'a>)) -> bool;
}

impl<'a> SheetDynExt<'a> for Sheet<'_, 'a> {
    #[inline]
    fn body(self, f: impl FnOnce(&mut Ui<'a>)) -> bool {
        let mut slot = Some(f);
        place_sheet(self, &mut |ui| {
            if let Some(f) = slot.take() {
                f(ui);
            }
        })
    }
}

/// Type-erased `Ui::with_theme` helper.
pub trait UiDynExt<'a> {
    fn with_theme_body(&mut self, theme: Theme, f: impl FnOnce(&mut Ui<'a>));
}

impl<'a> UiDynExt<'a> for Ui<'a> {
    #[inline]
    fn with_theme_body(&mut self, theme: Theme, f: impl FnOnce(&mut Ui<'a>)) {
        let mut slot = Some(f);
        place_with_theme(self, theme, &mut |ui| {
            if let Some(f) = slot.take() {
                f(ui);
            }
        });
    }
}

/// Semantic tone for native `cpui::Badge`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TagTone {
    Neutral,
    Primary,
    Success,
    Warning,
}

/// Draws CandyKit's Plan A logo (open rounded frame + centered rounded square
/// core + top-right bright dot) using `cpui::Canvas` vector primitives (Spec §3).
pub fn draw_brand_logo(ui: &mut Ui<'_>, size: f32, dark_t: f32) {
    let t = dark_t.clamp(0.0, 1.0);
    ui.canvas(size, size).paint(move |p| {
        let (w, h) = p.size();
        let s: f32 = w.min(h) / 108.0;

        let plate_rect = Rect::new(3.0 * s, 3.0 * s, 102.0 * s, 102.0 * s);
        let bg_top = Color::hex(0xFFFFFF).mix(Color::hex(0x1A2130), t);
        let bg_bot = Color::hex(0xF5F8FC).mix(Color::hex(0x0E131D), t);
        let bg_stops = [ColorStop::new(bg_top, 0.0), ColorStop::new(bg_bot, 1.0)];
        p.fill_gradient(
            plate_rect,
            26.0 * s,
            GradientShape::Linear(180.0),
            &bg_stops,
        );

        let mut rim_path = Path::new();
        rim_path.rounded_rect(plate_rect, 26.0 * s);
        let rim_color = Color::hex(0xDCE2EC).mix(Color::hex(0xFFFFFF).alpha(0.11), t);
        let rim_w = (2.4f32 * s).max(1.0);
        p.stroke_path(&rim_path, StrokeStyle::new(rim_w), rim_color);

        let small = size <= 24.0;
        let sw = if small { 9.4 } else { 8.4 } * s;
        let (x0, x1, r) = if small {
            (25.0 * s, 83.0 * s, 13.0 * s)
        } else {
            (29.0 * s, 79.0 * s, 12.0 * s)
        };
        let mut frame = Path::new();
        frame
            .move_to(x1, 49.0 * s)
            .line_to(x1, x1 - r)
            .quad_to(x1, x1, x1 - r, x1)
            .line_to(x0 + r, x1)
            .quad_to(x0, x1, x0, x1 - r)
            .line_to(x0, x0 + r)
            .quad_to(x0, x0, x0 + r, x0)
            .line_to(59.0 * s, x0);

        let main_color = Color::hex(0x2558D4).mix(Color::hex(0x6B96FF), t);
        let core_color = Color::hex(0x3B72F2).mix(Color::hex(0xB3D0FF), t);
        let dot_color = Color::hex(0x2E64E6).mix(Color::hex(0x82A9FF), t);

        p.stroke_path(
            &frame,
            StrokeStyle::new(sw)
                .cap(LineCap::Round)
                .join(LineJoin::Round),
            main_color,
        );

        let (cx, cs, cr) = if small {
            (43.0 * s, 22.0 * s, 5.5 * s)
        } else {
            (43.5 * s, 21.0 * s, 6.0 * s)
        };
        let mut core_path = Path::new();
        core_path.rounded_rect(Rect::new(cx, cx, cs, cs), cr);
        p.fill_path(&core_path, FillRule::NonZero, core_color);

        let (dx, dy, dr) = if small {
            (77.5 * s, 30.5 * s, 6.6 * s)
        } else {
            (74.5 * s, 33.5 * s, 5.4 * s)
        };
        let mut dot_path = Path::new();
        dot_path.rounded_rect(Rect::new(dx - dr, dy - dr, dr * 2.0, dr * 2.0), dr);
        p.fill_path(&dot_path, FillRule::NonZero, dot_color);
    });
}

/// Builds monotonic 24-hour solar gradient stops with a continuous sunlit
/// daytime plateau and crisp twilight transitions centered directly on
/// `rise_frac` and `set_frac` (handles both standard and inverted schedules
/// without complementary blue-to-yellow RGB mud).
fn solar_gradient_stops(pal: CandyPalette, rise_frac: f32, set_frac: f32) -> [ColorStop; 9] {
    let day_edge = pal.solar_day.mix(pal.solar_dawn, 0.22);
    let (lo, hi, outer, inner_edge, inner_peak) = if rise_frac <= set_frac {
        (
            rise_frac,
            set_frac,
            pal.solar_night,
            day_edge,
            pal.solar_day,
        )
    } else {
        (
            set_frac,
            rise_frac,
            day_edge,
            pal.solar_night,
            pal.solar_night,
        )
    };
    let lo = lo.clamp(0.01, 0.95);
    let hi = hi.clamp((lo + 0.04).min(0.99), 0.99);
    let span = hi - lo;
    // Wide enough (~14 entries of cpui-render's 256-bin gradient LUT) to avoid
    // visible vertical stair-stepping while keeping transitions anchored on lo/hi.
    let trans = (span * 0.22).min(0.055);
    let mid = (lo + hi) * 0.5;
    let out_l = (lo - trans).clamp(0.0, lo);
    let in_l = (lo + trans * 1.35).min(mid);
    let in_r = (hi - trans * 1.35).max(mid);
    let out_r = (hi + trans).clamp(hi, 1.0);
    [
        ColorStop::new(outer, 0.0),
        ColorStop::new(outer, out_l),
        ColorStop::new(pal.solar_dawn, lo),
        ColorStop::new(inner_edge, in_l),
        ColorStop::new(inner_peak, mid),
        ColorStop::new(inner_edge, in_r),
        ColorStop::new(pal.solar_dawn, hi),
        ColorStop::new(outer, out_r),
        ColorStop::new(outer, 1.0),
    ]
}

/// Draws the 24-hour read-only solar timeline with precision ticks and a
/// smoothly gliding vertical needle (`320ms Decelerate`, Spec §4.2).
#[allow(clippy::too_many_arguments)]
pub fn draw_solar_timeline(
    ui: &mut Ui<'_>,
    p: &CandyPalette,
    sunrise_min: i32,
    sunset_min: i32,
    now_min: i32,
    sunrise_lbl: String,
    sunset_lbl: String,
    tip: &str,
    reduced_motion: bool,
) {
    let pal = *p;
    let rise_target = (sunrise_min.clamp(0, 1440) as f32) / 1440.0;
    let set_target = (sunset_min.clamp(0, 1440) as f32) / 1440.0;
    let now_target = (now_min.clamp(0, 1440) as f32) / 1440.0;

    let motion = decel(0.32, reduced_motion);
    let rise_frac = ui.animate_with("solar_rise_frac", rise_target, motion);
    let set_frac = ui.animate_with("solar_set_frac", set_target, motion);
    let now_frac = ui.animate_with("solar_now_frac", now_target, motion);
    let now_hhmm = format!(
        "{:02}:{:02}",
        (now_min / 60).clamp(0, 23),
        (now_min % 60).clamp(0, 59)
    );
    let now_text = crate::t_args("theme_solar_now", &[&now_hhmm]);

    let resp = ui.canvas(Sizing::FILL, 64.0).paint(move |painter| {
        let (w, _h) = painter.size();
        let bar_y = 26.0;
        let bar_h = 8.0;
        let bar_rect = Rect::new(0.0, bar_y, w, bar_h);

        let stops = solar_gradient_stops(pal, rise_frac, set_frac);
        painter.fill_gradient(bar_rect, 4.0, GradientShape::Linear(90.0), &stops);

        let nx = (now_frac * w).clamp(4.0, (w - 4.0).max(4.0));
        painter.rounded(Rect::new(nx - 3.25, bar_y - 5.0, 6.5, 18.0), 3.25, pal.l1);
        painter.rounded(
            Rect::new(nx - 1.25, bar_y - 4.0, 2.5, 16.0),
            1.25,
            pal.primary,
        );

        let tag_font = Font::ui(10.5).weight(FontWeight::SEMIBOLD).tabular_nums();
        let tw = painter.measure(tag_font, &now_text) + 14.0;
        let tx = (nx - tw * 0.5).clamp(0.0, (w - tw).max(0.0));
        painter.rounded(Rect::new(tx, 0.0, tw, 18.0), 9.0, pal.primary);
        painter.text(tag_font, (tx + 7.0, 1.5), &now_text, pal.on_primary);

        let tick_y = bar_y + bar_h + 6.0;
        for i in 0..=12 {
            let x = (i as f32 / 12.0) * (w - 2.0) + 1.0;
            let major = i % 3 == 0;
            let th = if major { 7.0 } else { 4.0 };
            let color = if major { pal.text3 } else { pal.outline };
            painter.rect(Rect::new(x, tick_y, 1.0, th), color);
        }

        let lbl_font = Font::ui(10.5).tabular_nums();
        let lbl_y = tick_y + 10.0;
        let rise_pos = rise_frac.clamp(0.16, 0.39);
        let set_pos = set_frac.clamp(0.61, 0.84);
        let labels = [
            ("00:00".to_string(), 0.0f32, false),
            (sunrise_lbl.clone(), rise_pos, true),
            ("12:00".to_string(), 0.50, false),
            (sunset_lbl.clone(), set_pos, true),
            ("24:00".to_string(), 1.0, false),
        ];
        for (idx, (text, frac, emphasize)) in labels.iter().enumerate() {
            let lw = painter.measure(lbl_font, text);
            let x = match idx {
                0 => 0.0,
                4 => (w - lw).max(0.0),
                _ => (w * frac - lw * 0.5).clamp(0.0, (w - lw).max(0.0)),
            };
            let color = if *emphasize { pal.text2 } else { pal.text3 };
            painter.text(lbl_font, (x, lbl_y), text, color);
        }
    });
    if !tip.is_empty() {
        ui.tooltip_with(&resp, tip);
    }
}

/// Compact 24-hour solar progress micro-bar (`10px` height) for the Home
/// Day/Night Bento card, sharing the exact Mineral Cobalt solar gradient and
/// smoothly animated vertical needle with `draw_solar_timeline`.
pub fn draw_solar_micro_bar(
    ui: &mut Ui<'_>,
    p: &CandyPalette,
    sunrise_min: i32,
    sunset_min: i32,
    now_min: i32,
    reduced_motion: bool,
) {
    let pal = *p;
    let rise_target = (sunrise_min.clamp(0, 1440) as f32) / 1440.0;
    let set_target = (sunset_min.clamp(0, 1440) as f32) / 1440.0;
    let now_target = (now_min.clamp(0, 1440) as f32) / 1440.0;

    let motion = decel(0.32, reduced_motion);
    let rise_frac = ui.animate_with("home_solar_rise", rise_target, motion);
    let set_frac = ui.animate_with("home_solar_set", set_target, motion);
    let now_frac = ui.animate_with("home_solar_now", now_target, motion);

    ui.canvas(Sizing::FILL, 10.0).paint(move |painter| {
        let (w, _h) = painter.size();
        let bar_y = 2.0;
        let bar_h = 6.0;
        let bar_rect = Rect::new(0.0, bar_y, w, bar_h);

        let stops = solar_gradient_stops(pal, rise_frac, set_frac);
        painter.fill_gradient(bar_rect, 3.0, GradientShape::Linear(90.0), &stops);

        let nx = (now_frac * w).clamp(3.0, (w - 3.0).max(3.0));
        painter.rounded(Rect::new(nx - 2.75, 0.0, 5.5, 10.0), 2.75, pal.l1);
        painter.rounded(Rect::new(nx - 1.25, 0.5, 2.5, 9.0), 1.25, pal.primary);
    });
}

/// Page header: 18px SemiBold title on left, optional right slot.
#[inline]
pub fn page_header(
    ui: &mut Ui<'_>,
    p: &CandyPalette,
    title: &str,
    right: impl FnOnce(&mut Ui<'_>),
) {
    let mut slot = Some(right);
    page_header_inner(ui, p, title, &mut |ui| {
        if let Some(f) = slot.take() {
            f(ui);
        }
    });
}

#[inline(never)]
fn page_header_inner(
    ui: &mut Ui<'_>,
    p: &CandyPalette,
    title: &str,
    right: &mut dyn FnMut(&mut Ui<'_>),
) {
    ui.row()
        .w_fill()
        .justify_between()
        .items_center()
        .body(|ui| {
            ui.text(title)
                .text_size(FS_PAGE)
                .font_semibold()
                .text_color(p.text1);
            right(ui);
        });
}

/// Group section label (`12px / 600 / Text3`).
pub fn section_label(ui: &mut Ui<'_>, p: &CandyPalette, text: &str) {
    ui.text(text)
        .text_size(FS_CTRL)
        .font_semibold()
        .text_color(p.text3)
        .mt(14.0)
        .mb(6.0)
        .ml(2.0);
}

/// Top section label with tight top spacing.
pub fn section_label_first(ui: &mut Ui<'_>, p: &CandyPalette, text: &str) {
    ui.text(text)
        .text_size(FS_CTRL)
        .font_semibold()
        .text_color(p.text3)
        .mt(2.0)
        .mb(6.0)
        .ml(2.0);
}

/// Pure solid `L1` card container with `1px` `Outline` border and `14px` radius.
#[inline]
pub fn l1_card(ui: &mut Ui<'_>, p: &CandyPalette, body: impl FnOnce(&mut Ui<'_>)) {
    let mut slot = Some(body);
    l1_card_inner(ui, p, &mut |ui| {
        if let Some(f) = slot.take() {
            f(ui);
        }
    });
}

#[inline(never)]
fn l1_card_inner(ui: &mut Ui<'_>, p: &CandyPalette, body: &mut dyn FnMut(&mut Ui<'_>)) {
    let mut c = ui
        .column()
        .w_fill()
        .bg(p.l1)
        .border(1.0, p.outline)
        .rounded(R_CARD)
        .p(2.0);
    if !p.dark {
        c = c.shadow(4.0, 1.0, p.shadow_card);
    }
    place_container(c, body);
}

/// Drawer inner `L1` card (`12px` radius, `11px 13px` padding, `10px` gap).
#[inline]
pub fn sheet_card(ui: &mut Ui<'_>, p: &CandyPalette, title: &str, body: impl FnOnce(&mut Ui<'_>)) {
    let mut slot = Some(body);
    sheet_card_inner(ui, p, title, &mut |ui| {
        if let Some(f) = slot.take() {
            f(ui);
        }
    });
}

#[inline(never)]
fn sheet_card_inner(
    ui: &mut Ui<'_>,
    p: &CandyPalette,
    title: &str,
    body: &mut dyn FnMut(&mut Ui<'_>),
) {
    ui.column().w_fill().gap(6.0).body(|ui| {
        if !title.is_empty() {
            ui.text(title)
                .text_size(FS_META)
                .font_semibold()
                .text_color(p.text3)
                .ml(2.0);
        }
        place_container(
            ui.column()
                .w_fill()
                .bg(p.l1)
                .border(1.0, p.outline)
                .rounded(R_SHEET_CARD)
                .px(13.0)
                .py(11.0)
                .gap(10.0),
            body,
        );
    });
}

/// Native `cpui::Separator` inside an `L1` card.
pub fn row_divider(ui: &mut Ui<'_>, _p: &CandyPalette) {
    ui.row().w_fill().px(10.0).body(|ui| {
        ui.separator();
    });
}

/// Standard setting row inside an `L1` card.
/// Tooltips belong directly on the interactive right-hand control(s) rather
/// than the static left label so hover and keyboard-focus tips always anchor
/// tightly to the control being operated, with zero double tooltips.
///
/// Only the static left text column fades smoothly on `disabled`, while the
/// right-hand control(s) rely on `cpui`'s single native `.disabled(true)` dim
/// — preventing double-dimming (`0.44 * 0.44 = 19%`)!
#[inline]
pub fn setting_row(
    ui: &mut Ui<'_>,
    p: &CandyPalette,
    title: &str,
    subtitle: Option<&str>,
    disabled: bool,
    right: impl FnOnce(&mut Ui<'_>),
) {
    let mut slot = Some(right);
    setting_row_inner(ui, p, title, subtitle, disabled, &mut |ui| {
        if let Some(f) = slot.take() {
            f(ui);
        }
    });
}

#[inline(never)]
fn setting_row_inner(
    ui: &mut Ui<'_>,
    p: &CandyPalette,
    title: &str,
    subtitle: Option<&str>,
    disabled: bool,
    right: &mut dyn FnMut(&mut Ui<'_>),
) {
    let reduced = ui.theme().motion == 0.0;
    let text_op = ui.animate_with(
        ("row_op", title),
        if disabled { 0.54 } else { 1.0 },
        decel(0.15, reduced),
    );
    ui.row()
        .w_fill()
        .justify_between()
        .items_center()
        .gap(12.0)
        .px(12.0)
        .py(10.0)
        .body(|ui| {
            ui.column()
                .w(Sizing::FILL)
                .gap(2.0)
                .opacity(text_op)
                .body(|ui| {
                    ui.text(title)
                        .text_size(FS_BODY)
                        .font_medium()
                        .text_color(p.text1);
                    if let Some(sub) = subtitle
                        && !sub.is_empty()
                    {
                        ui.text(sub)
                            .text_size(FS_SUB)
                            .text_color(p.text2)
                            .truncate();
                    }
                });
            let mut slot = ui.row().items_center();
            if disabled {
                slot = slot.disabled(true);
            }
            place_container(slot, right);
        });
}

/// Subtle `1px × 18px` vertical divider separating split-row navigation or
/// icon actions from an independent toggle switch.
pub fn vertical_row_divider(ui: &mut Ui<'_>, p: &CandyPalette) {
    ui.container(cpui::Style::default().w(1.0).h(18.0).bg(p.divider));
}

/// Native `cpui::Badge` mapped to CandyKit semantic tones.
pub fn pill_tag(ui: &mut Ui<'_>, _p: &CandyPalette, text: &str, tone: TagTone) {
    let badge = ui.badge(text);
    match tone {
        TagTone::Neutral => {
            drop(badge);
        }
        TagTone::Primary => {
            drop(badge.primary());
        }
        TagTone::Success => {
            drop(badge.success());
        }
        TagTone::Warning => {
            drop(badge.warning());
        }
    }
}

/// Native `cpui::Button`-backed toggle chip for preset chips, lock keys, and
/// weekdays. Uses `Outline` when inactive and `Secondary` scoped to Mineral
/// Cobalt `primary_container` when active so BOTH active and inactive states
/// keep full native Rest / Hover / Active (press-down) / Focus feedback
/// (whereas `cpui 0.2.1`'s `Toggle` drops hover & press feedback once active).
#[allow(clippy::too_many_arguments)]
pub fn chip_button(
    ui: &mut Ui<'_>,
    _key: impl Hash,
    p: &CandyPalette,
    label: &str,
    active: bool,
    tip: Option<&str>,
    disabled: bool,
    _reduced_motion: bool,
) -> bool {
    if active {
        let mut th = ui.theme();
        th.secondary = p.primary_container;
        th.secondary_foreground = p.on_primary_container;
        let mut clicked = false;
        ui.with_theme_body(th, |ui| {
            let mut el = ui.button(label).small().disabled(disabled);
            if let Some(tip) = tip
                && !tip.is_empty()
            {
                el = el.tooltip(tip);
            }
            clicked = el.clicked();
        });
        clicked
    } else {
        let mut el = ui.button(label).outline().small().disabled(disabled);
        if let Some(tip) = tip
            && !tip.is_empty()
        {
            el = el.tooltip(tip);
        }
        el.clicked()
    }
}

/// Native `cpui::Button`-backed chip for weekday selection (`一..日`).
pub fn day_chip(
    ui: &mut Ui<'_>,
    key: impl Hash,
    p: &CandyPalette,
    label: &str,
    active: bool,
    reduced_motion: bool,
) -> bool {
    chip_button(ui, key, p, label, active, None, false, reduced_motion)
}

/// Smoothly expanding/collapsing `cpui::Alert` paused banner (`160ms` in /
/// `120ms` out), borrowing Winc's staged content reveal so clipped text never
/// flashes mid-expand or mid-collapse.
pub fn animated_paused_banner(
    ui: &mut Ui<'_>,
    key: impl Hash,
    _p: &CandyPalette,
    show: bool,
    text: &str,
    reduced_motion: bool,
) {
    let dur = if show { 0.16 } else { 0.12 };
    let t = ui.animate_with(
        ("paused_banner", key),
        if show { 1.0 } else { 0.0 },
        decel(dur, reduced_motion),
    );
    if t <= 0.01 {
        return;
    }
    let x = ((t - 0.55) / 0.45).clamp(0.0, 1.0);
    let reveal = x * x * (3.0 - 2.0 * x);
    ui.column()
        .w_fill()
        .h(42.0 * t)
        .mb(10.0 * t)
        .opacity(reveal)
        .overflow_hidden()
        .body(|ui| {
            ui.alert(text);
        });
}

/// `30×30` icon badge using native `ui.icon(...)` with smooth `150ms` lit blend.
pub fn animated_icon_badge(
    ui: &mut Ui<'_>,
    key: impl Hash,
    p: &CandyPalette,
    icon: IconName,
    lit: bool,
    soft_primary: bool,
    reduced_motion: bool,
) {
    let (bg, fg) = if soft_primary {
        (p.primary_container, p.on_primary_container)
    } else {
        let t = ui.animate_with(
            ("badge_lit", key),
            if lit { 1.0 } else { 0.0 },
            decel(0.15, reduced_motion),
        );
        (p.l2.mix(p.primary, t), p.text2.mix(p.on_primary, t))
    };
    ui.row()
        .w(30.0)
        .h(30.0)
        .rounded(R_CTRL)
        .bg(bg)
        .items_center()
        .justify_center()
        .body(|ui| {
            ui.icon(icon).size(16.0).text_color(fg);
        });
}

/// `28×28` subtle row icon container using native `ui.icon(...)`.
pub fn row_icon_box(ui: &mut Ui<'_>, p: &CandyPalette, icon: IconName) {
    ui.row()
        .w(28.0)
        .h(28.0)
        .rounded(R_CTRL)
        .bg(p.l0)
        .border(1.0, p.divider)
        .items_center()
        .justify_center()
        .body(|ui| {
            ui.icon(icon).size(14.0).text_color(p.text2);
        });
}

/// Parses `"HH:MM"` into `Option<cpui::Time>`.
pub fn parse_cpui_time(s: &str) -> Option<Time> {
    let (h, m) = s.trim().split_once(':')?;
    let hh: u8 = h.parse().ok()?;
    let mm: u8 = m.parse().ok()?;
    Time::new(hh, mm)
}

/// Formats `cpui::Time` as `"HH:MM"`.
pub fn format_cpui_time(t: Time) -> String {
    format!("{:02}:{:02}", t.hour(), t.minute())
}

/// Native `cpui::TimeInput` (forced 24-hour via `candy_locale`) bound to `"HH:MM"`.
/// Uses native `Sizing::Fit` so `HH:MM` sits centered with equal left/right padding.
pub fn time_hhmm_input(
    ui: &mut Ui<'_>,
    value: &mut String,
    fallback: &str,
    tip: Option<&str>,
) -> bool {
    let mut t = parse_cpui_time(value).or_else(|| parse_cpui_time(fallback));
    let mut el = ui.time_input(&mut t).small();
    if let Some(tip) = tip {
        el = el.tooltip(tip);
    }
    let changed = el.changed();
    if changed && let Some(new_t) = t {
        *value = format_cpui_time(new_t);
        return true;
    }
    false
}

/// Digit-only bounded integer input built from native `cpui::TextInput` +
/// `−`/`+` native buttons. Blocks non-digit characters immediately while
/// typing, caps max digit length to `max`, allows intermediate partial typing
/// (e.g. typing `4` on the way to `45` when `min = 10`), and clamps/restores
/// cleanly on blur.
pub fn int_input(
    ui: &mut Ui<'_>,
    key: impl Hash + Copy,
    value: &mut i32,
    min: i32,
    max: i32,
    tip: Option<&str>,
) -> bool {
    let (lo, hi) = (min.min(max), min.max(max));
    let max_digits = hi.unsigned_abs().to_string().len().max(1);
    // Unified compact width across all numeric fields: `56 + 4 + 28 + 4 + 28 = 120px`,
    // matching the `120px` action Select directly below on Power Management for
    // exact vertical edge alignment while comfortably fitting 5 digits (`10080`).
    let width = 56.0;
    let state_key = ("int_input", key);
    let (mut buf, mut last_synced, mut was_focused) =
        ui.local(state_key, || (value.to_string(), *value, false));

    if !was_focused && (*value != last_synced || buf.parse::<i32>().ok() != Some(*value)) {
        buf = value.to_string();
        last_synced = *value;
    }

    let mut changed = false;
    let locale = ui.locale();
    let dec_lbl = locale.decrease;
    let inc_lbl = locale.increase;

    ui.row().items_center().gap(4.0).body(|ui| {
        let mut el = ui
            .text_input(&mut buf)
            .small()
            .w(width)
            .max_length(max_digits);
        if let Some(t) = tip
            && !t.is_empty()
        {
            el = el.tooltip(t);
        }
        let resp = el.response();
        let focused = resp.focused();

        if resp.changed() {
            buf.retain(|c| c.is_ascii_digit());
            if let Ok(n) = buf.parse::<i32>() {
                if n > hi {
                    buf = hi.to_string();
                    if *value != hi {
                        *value = hi;
                        last_synced = hi;
                        changed = true;
                    }
                } else if n >= lo && *value != n {
                    *value = n;
                    last_synced = n;
                    changed = true;
                }
            }
        }

        if focused {
            if ui.key_pressed(Key::Up) {
                let next = value.saturating_add(1).clamp(lo, hi);
                if next != *value {
                    *value = next;
                    changed = true;
                }
                buf = value.to_string();
                last_synced = *value;
            } else if ui.key_pressed(Key::Down) {
                let next = value.saturating_sub(1).clamp(lo, hi);
                if next != *value {
                    *value = next;
                    changed = true;
                }
                buf = value.to_string();
                last_synced = *value;
            }
        }

        if was_focused && !focused {
            if let Ok(n) = buf.parse::<i32>() {
                let clamped = n.clamp(lo, hi);
                if clamped != *value {
                    *value = clamped;
                    changed = true;
                }
            }
            buf = value.to_string();
            last_synced = *value;
        }
        was_focused = focused;

        if ui
            .button(dec_lbl)
            .outline()
            .small()
            .icon(IconName::Minus)
            .icon_only()
            .tooltip(dec_lbl)
            .disabled(*value <= lo)
            .clicked()
        {
            let next = value.saturating_sub(1).clamp(lo, hi);
            if next != *value {
                *value = next;
                changed = true;
            }
            buf = value.to_string();
            last_synced = *value;
        }
        if ui
            .button(inc_lbl)
            .outline()
            .small()
            .icon(IconName::Plus)
            .icon_only()
            .tooltip(inc_lbl)
            .disabled(*value >= hi)
            .clicked()
        {
            let next = value.saturating_add(1).clamp(lo, hi);
            if next != *value {
                *value = next;
                changed = true;
            }
            buf = value.to_string();
            last_synced = *value;
        }
    });

    ui.local_mut(
        state_key,
        || (String::new(), 0i32, false),
        |slot| {
            *slot = (buf, last_synced, was_focused);
        },
    );
    changed
}

/// Parses `"YYYY-MM-DD"` into `Option<cpui::Date>`.
pub fn parse_cpui_date(s: &str) -> Option<Date> {
    let mut parts = s.trim().split('-');
    let y: i32 = parts.next()?.parse().ok()?;
    let m: u8 = parts.next()?.parse().ok()?;
    let d: u8 = parts.next()?.parse().ok()?;
    Date::new(y, m, d)
}

/// Formats `cpui::Date` as `"YYYY-MM-DD"`.
pub fn format_cpui_date(d: Date) -> String {
    format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day())
}

/// Native `cpui::DropdownMenu`-backed select supporting grouped separators and
/// action entries (used where `cpui::Select`'s flat list cannot express groups).
pub enum MenuChoice<V> {
    Option {
        value: V,
        label: String,
    },
    Sep,
    Action {
        value: V,
        label: String,
        danger: bool,
    },
}

#[allow(clippy::too_many_arguments)]
pub fn menu_select<V: PartialEq + Clone>(
    ui: &mut Ui<'_>,
    _p: &CandyPalette,
    current_label: &str,
    current_value: &V,
    choices: &[MenuChoice<V>],
    width: Sizing,
    disabled: bool,
    tip: Option<&str>,
) -> Option<V> {
    let th = ui.theme();
    let mut row = ui
        .row()
        .w(width)
        .h(th.control_height_sm)
        .px(10.0)
        .gap(8.0)
        .rounded(th.radius)
        .bg(th.surface)
        .border(1.0, th.border_strong)
        .items_center()
        .justify_between();
    if disabled {
        row = row.disabled(true).opacity(th.disabled_opacity);
    } else {
        row = row
            .hover(move |s| s.bg(th.muted))
            .active(move |s| s.bg(th.muted.mix(th.foreground, 0.06)));
    }
    let trigger = row.body_with_response(|ui| {
        ui.text(current_label)
            .text_size(FS_CTRL)
            .text_color(th.foreground)
            .w(Sizing::FILL)
            .truncate();
        ui.icon(IconName::ChevronDown)
            .size(12.0)
            .text_color(th.muted_foreground);
    });
    if let Some(t) = tip
        && !t.is_empty()
    {
        ui.tooltip_with(&trigger, t);
    }
    let mut picked: Option<V> = None;
    if !disabled {
        ui.dropdown_menu(&trigger)
            .side(Side::Bottom)
            .align(Align::End)
            .children(|ui| {
                for choice in choices {
                    match choice {
                        MenuChoice::Sep => ui.menu_separator(),
                        MenuChoice::Option { value, label } => {
                            let is_sel = value == current_value;
                            if ui.menu_item(label).checked(is_sel).clicked() {
                                picked = Some(value.clone());
                            }
                        }
                        MenuChoice::Action {
                            value,
                            label,
                            danger,
                        } => {
                            let mut item = ui.menu_item(label);
                            if *danger {
                                item = item.danger();
                            }
                            if item.clicked() {
                                picked = Some(value.clone());
                            }
                        }
                    }
                }
            });
    }
    picked
}

/// Scoped `cpui::Theme` for right-side `Sheet` drawer outer shell (`L0` canvas
/// contrasting inner `L1` cards + crisp subtle border). Clears outer sheet
/// shadow to avoid `cpui 0.2.1`'s `overflow_hidden` shadow-in-corner-tile
/// square artifact; `sheet_inner_theme` restores `p.shadow_l3` for inner popups.
pub fn sheet_canvas_theme(ui: &Ui<'_>, p: &CandyPalette) -> cpui::Theme {
    let mut t = ui.theme();
    t.surface = p.l0;
    t.shadow = Color::hex(0x000000).alpha(0.0);
    t.border = if p.dark {
        Color::hex(0xFFFFFF).alpha(0.08)
    } else {
        p.outline
    };
    t
}

/// Scoped `cpui::Theme` for `Segmented` controls so dark mode maintains clear
/// separation between the recessed track (`#1B1F28`, legible on both `L0` and
/// `L1` surfaces) and the elevated active thumb (`#30384A`) without muddy shadow.
pub fn segmented_theme(ui: &Ui<'_>, p: &CandyPalette) -> cpui::Theme {
    let mut t = ui.theme();
    if p.dark {
        t.muted = Color::hex(0x1B1F28);
        t.surface = Color::hex(0x30384A);
        t.shadow = Color::hex(0x000000).alpha(0.24);
    } else {
        t.muted = p.l2;
        t.surface = p.l3;
        t.shadow = Color::hex(0x0B0F19).alpha(0.08);
    }
    t
}

/// Restores true `L3` `surface`, `Outline` `border`, and `shadow_l3` inside a
/// right-side `Sheet` body so inner `Select`, `DropdownMenu`, `DatePicker`,
/// and inputs render with crisp floating elevation.
pub fn sheet_inner_theme(ui: &Ui<'_>, p: &CandyPalette) -> cpui::Theme {
    let mut t = ui.theme();
    t.surface = p.l3;
    t.border = p.outline;
    t.shadow = p.shadow_l3;
    t
}

/// Quiet native `cpui::Button::ghost()` compact icon button (full focus ring &
/// AccessKit support). When `danger` is true, hover fades into soft semantic
/// rose (`p.error_bg`) while remaining calm at rest.
pub fn ghost_icon_btn(
    ui: &mut Ui<'_>,
    p: &CandyPalette,
    icon: IconName,
    tip: &str,
    danger: bool,
    disabled: bool,
) -> bool {
    if danger && !disabled {
        let mut th = ui.theme();
        th.muted = if p.dark {
            Color::hex(0x452229)
        } else {
            p.error_bg
        };
        let mut clicked = false;
        ui.with_theme_body(th, |ui| {
            clicked = ui
                .button("")
                .ghost()
                .small()
                .icon(icon)
                .icon_only()
                .tooltip(tip)
                .clicked();
        });
        clicked
    } else {
        ui.button("")
            .ghost()
            .small()
            .icon(icon)
            .icon_only()
            .tooltip(tip)
            .disabled(disabled)
            .clicked()
    }
}
