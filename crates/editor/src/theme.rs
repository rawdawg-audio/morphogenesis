//! The editor's own dark theme.
//!
//! Colour is assigned by the job it does. Text wears [`TEXT`] and [`DIM`].
//! The two stereo channels are the only data series and have one colour
//! each ([`LEFT`], [`RIGHT`]) wherever they are plotted. The status colours
//! ([`GOOD`], [`WARN`], [`HOT`]) are never used for a series and always
//! come with words. The field's own palette is in [`crate::field_view`].

use egui::{Color32, CornerRadius, Stroke, Visuals};
use mor_core::params::Mode;

pub const BG: Color32 = Color32::from_rgb(10, 11, 18);
pub const PANEL: Color32 = Color32::from_rgb(18, 20, 32);
pub const RAISED: Color32 = Color32::from_rgb(30, 33, 52);
pub const HOVER: Color32 = Color32::from_rgb(44, 48, 76);
pub const TEXT: Color32 = Color32::from_rgb(214, 218, 235);
pub const DIM: Color32 = Color32::from_rgb(134, 140, 166);
/// Group titles and the selected control.
pub const ACCENT: Color32 = Color32::from_rgb(152, 135, 239);
/// The left channel, in every plot.
pub const LEFT: Color32 = Color32::from_rgb(0x33, 0x8c, 0xed);
/// The right channel, in every plot.
pub const RIGHT: Color32 = Color32::from_rgb(0xe7, 0x66, 0x24);
/// Value text.
pub const COLD: Color32 = Color32::from_rgb(120, 200, 245);
/// Status: as it should be.
pub const GOOD: Color32 = Color32::from_rgb(0x0a, 0xac, 0x23);
/// Status: worth knowing.
pub const WARN: Color32 = Color32::from_rgb(0xfb, 0xb3, 0x15);
/// Status: wrong.
pub const HOT: Color32 = Color32::from_rgb(0xeb, 0x62, 0x63);
/// What is drawn over the field: paths and seed marks.
pub const OVERLAY: Color32 = Color32::from_rgb(250, 250, 250);
/// The ring under an overlay mark, so it reads on any colour of the field.
pub const HALO: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 190);
/// An injection mark over the field.
pub const INJECTION: Color32 = RIGHT;

/// The accent of an engine's panel and selector.
pub fn accent(mode: Mode) -> Color32 {
    match mode {
        Mode::Scan => Color32::from_rgb(120, 200, 245),
        Mode::Spectrum => Color32::from_rgb(152, 135, 239),
        Mode::Colony => Color32::from_rgb(0, 190, 154),
    }
}

/// Applies the theme to a context. Idempotent.
pub fn apply(ctx: &egui::Context) {
    let mut v = Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = PANEL;
    v.extreme_bg_color = Color32::from_rgb(6, 7, 12);
    v.faint_bg_color = PANEL;
    v.override_text_color = Some(TEXT);
    v.selection.bg_fill = ACCENT.gamma_multiply(0.55);
    v.selection.stroke = Stroke::new(1.0, TEXT);
    v.hyperlink_color = COLD;
    let r = CornerRadius::same(4);
    for (w, fill) in [
        (&mut v.widgets.noninteractive, PANEL),
        (&mut v.widgets.inactive, RAISED),
        (&mut v.widgets.hovered, HOVER),
        (&mut v.widgets.active, ACCENT.gamma_multiply(0.7)),
        (&mut v.widgets.open, HOVER),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.corner_radius = r;
        w.fg_stroke = Stroke::new(1.0, TEXT);
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, RAISED);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
    ctx.set_visuals(v);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(6.0, 4.0);
        s.spacing.slider_width = 110.0;
        s.spacing.interact_size.y = 18.0;
    });
}
