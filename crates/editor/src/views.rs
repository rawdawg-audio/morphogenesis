//! The pictures: the field with its overlay and scale, the three readout
//! views, the scope and the level bars.
//!
//! Geometry is computed by plain functions ([`wave_points`],
//! [`harmonic_bar`], [`tile_rect`], [`scope_points`], and those of
//! [`crate::field_view`]) that the tests check; the painters only draw what
//! those return. Every plot is drawn at a stated range: the field on the
//! fixed scale of its layer, the others at a power-of-two zoom that is
//! written next to them. Nothing is normalized to look lively.

use crate::field_view::{palette, Layer, Overlay};
use crate::theme;
use egui::{Align2, Color32, FontId, Pos2, Rect, Stroke, Vec2};
use mor_core::engine::key_hz;
use mor_core::readout::colony::{TILES, TILE_AXIS};
use mor_core::readout::spectrum::SHELLS;
use mor_core::readout::telemetry::FieldFrame;
use mor_core::readout::wavetable::{MipBlend, CUTOFFS, TABLE};

/// Keys whose harmonic limit the Spectrum view shows: A3, A5, A7.
pub const MASK_KEYS: [(u8, &str); 3] = [(57, "A3"), (81, "A5"), (105, "A7")];
/// `|Δ activity|` per tick that fills a tile's change bar.
pub const DELTA_FULL: f32 = 0.05;

fn small() -> FontId {
    FontId::monospace(10.0)
}

/// A line that reads on any colour of the field: the mark over a dark ring.
fn haloed_line(painter: &egui::Painter, points: Vec<Pos2>, colour: Color32, dashed: bool) {
    if points.len() < 2 {
        return;
    }
    if dashed {
        painter.extend(egui::Shape::dashed_line(&points, Stroke::new(4.0, theme::HALO), 5.0, 4.0));
        painter.extend(egui::Shape::dashed_line(&points, Stroke::new(1.5, colour), 5.0, 4.0));
    } else {
        painter.add(egui::Shape::line(points.clone(), Stroke::new(4.0, theme::HALO)));
        painter.add(egui::Shape::line(points, Stroke::new(1.5, colour)));
    }
}

/// The offsets at which a mark of `radius` around `centre` has to be drawn
/// so that the part that leaves `rect` comes back in on the opposite side.
fn wrapped_copies(rect: Rect, centre: Pos2, radius: f32) -> Vec<Pos2> {
    let mut out = Vec::with_capacity(4);
    for dx in [-1.0f32, 0.0, 1.0] {
        for dy in [-1.0f32, 0.0, 1.0] {
            let c = centre + Vec2::new(dx * rect.width(), dy * rect.height());
            if Rect::from_center_size(c, Vec2::splat(2.0 * radius + 6.0)).intersects(rect) {
                out.push(c);
            }
        }
    }
    out
}

/// Draws the picture of the field (the texture built from the frame) and
/// the overlay of the same frame.
pub fn paint_field(painter: &egui::Painter, rect: Rect, texture: egui::TextureId, overlay: &Overlay) {
    painter.image(texture, rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
    let clipped = painter.with_clip_rect(rect);
    // Where the field grew from: a small cross and the patch's outline.
    for (centre, radius) in &overlay.seeds {
        for c in wrapped_copies(rect, *centre, *radius) {
            clipped.circle_stroke(c, *radius, Stroke::new(1.0, theme::OVERLAY.gamma_multiply(0.28)));
            for (a, b) in [(Vec2::new(-4.0, 0.0), Vec2::new(4.0, 0.0)), (Vec2::new(0.0, -4.0), Vec2::new(0.0, 4.0))] {
                clipped.line_segment([c + a, c + b], Stroke::new(3.0, theme::HALO));
                clipped.line_segment([c + a, c + b], Stroke::new(1.0, theme::OVERLAY));
            }
        }
    }
    // What the notes did: a ring of the injection's radius, stronger for a
    // larger dose, fading with the age of the note in field ticks.
    for (centre, radius, mark) in &overlay.marks {
        let strength = (0.35 + 0.65 * mark.amount.clamp(0.0, 1.0)) * mark.fade;
        for c in wrapped_copies(rect, *centre, *radius) {
            clipped.circle_filled(c, *radius, theme::INJECTION.gamma_multiply(0.30 * strength));
            clipped.circle_stroke(c, *radius + 1.0, Stroke::new(3.0, theme::HALO.gamma_multiply(mark.fade)));
            clipped.circle_stroke(c, *radius, Stroke::new(1.5, theme::INJECTION.gamma_multiply(strength.max(0.25))));
        }
    }
    // The second probe (ADR 0006): thin and dimmed, under the paths it bends.
    if let Some(runs) = &overlay.probe {
        for run in runs {
            clipped.add(egui::Shape::line(run.clone(), Stroke::new(1.0, theme::OVERLAY.gamma_multiply(0.55))));
        }
    }
    // Where Scan reads: left solid, right dashed.
    if let Some(paths) = &overlay.paths {
        for (channel, runs) in paths.iter().enumerate().rev() {
            for run in runs {
                haloed_line(&clipped, run.clone(), theme::OVERLAY, channel == 1);
            }
        }
    }
    painter.rect_stroke(rect, 0.0, Stroke::new(1.0, theme::RAISED), egui::StrokeKind::Outside);
}

/// Draws the scale of `layer`: the palette from the bottom of its range to
/// the top, with the numbers at the ends and in the middle.
pub fn paint_scale(painter: &egui::Painter, rect: Rect, layer: Layer) {
    let bar = Rect::from_min_max(rect.left_top() + Vec2::new(0.0, 14.0), Pos2::new(rect.left() + 10.0, rect.bottom()));
    let steps = 64;
    for i in 0..steps {
        let (t0, t1) = (i as f32 / steps as f32, (i + 1) as f32 / steps as f32);
        let slice = Rect::from_min_max(
            Pos2::new(bar.left(), bar.bottom() - bar.height() * t1),
            Pos2::new(bar.right(), bar.bottom() - bar.height() * t0 + 0.5),
        );
        painter.rect_filled(slice, 0.0, palette((t0 + t1) * 0.5));
    }
    painter.rect_stroke(bar, 0.0, Stroke::new(1.0, theme::RAISED), egui::StrokeKind::Outside);
    painter.text(rect.left_top(), Align2::LEFT_TOP, layer.symbol(), FontId::monospace(11.0), theme::TEXT);
    let (lo, hi) = layer.range();
    let number = |v: f32| if layer == Layer::Blend { format!("{v:+.1}") } else { format!("{v:.2}") };
    let x = bar.right() + 3.0;
    let top = if layer == Layer::V { format!("≥{hi:.2}") } else { number(hi) };
    painter.text(Pos2::new(x, bar.top()), Align2::LEFT_TOP, top, small(), theme::DIM);
    painter.text(Pos2::new(x, bar.center().y), Align2::LEFT_CENTER, number((lo + hi) * 0.5), small(), theme::DIM);
    painter.text(Pos2::new(x, bar.bottom()), Align2::LEFT_BOTTOM, number(lo), small(), theme::DIM);
}

/// The vertical range a plot is drawn at for a peak of `peak`: the smallest
/// of 1, 1/2, 1/4 … 1/64 that holds it. A display zoom only, always
/// written next to the picture.
pub fn zoom_range(peak: f32) -> f32 {
    let mut range = 1.0f32;
    while range > 1.0 / 64.0 && peak <= range * 0.5 {
        range *= 0.5;
    }
    range
}

/// How a zoom range is written: `1` or `1/8`.
pub fn range_text(range: f32) -> String {
    if range >= 1.0 {
        "1".to_owned()
    } else {
        format!("1/{:.0}", 1.0 / range)
    }
}

/// Largest magnitude of the frame's target Scan waveform, both channels.
pub fn scan_peak(frame: &FieldFrame) -> f32 {
    (0..TABLE).fold(0.0f32, |p, m| p.max(frame.scan_wave(0, m).abs()).max(frame.scan_wave(1, m).abs()))
}

/// Largest harmonic amplitude of the frame, both channels.
pub fn shell_peak(frame: &FieldFrame) -> f32 {
    (1..=SHELLS).fold(0.0f32, |p, n| p.max(frame.shell(0, n)).max(frame.shell(1, n)))
}

/// One cycle of a waveform as a polyline in `rect`: `±range` is the full
/// height, the cycle starts on the left and its first sample is repeated on
/// the right (the waveform is periodic).
pub fn wave_points(sample: impl Fn(usize) -> f32, range: f32, rect: Rect) -> Vec<Pos2> {
    (0..=TABLE)
        .map(|m| {
            Pos2::new(
                rect.left() + rect.width() * m as f32 / TABLE as f32,
                rect.center().y - (sample(m % TABLE) / range).clamp(-1.0, 1.0) * rect.height() * 0.5,
            )
        })
        .collect()
}

fn legend_lr(painter: &egui::Painter, top_right: Pos2) {
    for (i, (name, colour)) in [("L", theme::LEFT), ("R", theme::RIGHT)].into_iter().enumerate() {
        let x = top_right.x - 44.0 + i as f32 * 24.0;
        painter.rect_filled(Rect::from_min_size(Pos2::new(x, top_right.y + 3.0), Vec2::new(8.0, 3.0)), 1.0, colour);
        painter.text(Pos2::new(x + 11.0, top_right.y), Align2::LEFT_TOP, name, small(), theme::DIM);
    }
}

/// Draws the frame's target Scan waveform, both channels, at `±range`.
pub fn paint_scan(painter: &egui::Painter, rect: Rect, frame: &FieldFrame, range: f32) {
    painter.rect_filled(rect, 4.0, theme::PANEL);
    let inner = rect.shrink2(Vec2::new(6.0, 14.0));
    painter.line_segment([inner.left_center(), inner.right_center()], Stroke::new(1.0, theme::RAISED));
    painter.add(egui::Shape::line(wave_points(|m| frame.scan_wave(1, m), range, inner), Stroke::new(2.0, theme::RIGHT)));
    painter.add(egui::Shape::line(wave_points(|m| frame.scan_wave(0, m), range, inner), Stroke::new(2.0, theme::LEFT)));
    painter.text(rect.left_top() + Vec2::new(6.0, 2.0), Align2::LEFT_TOP, format!("±{}", range_text(range)), small(), theme::DIM);
    painter.text(rect.left_bottom() + Vec2::new(6.0, -2.0), Align2::LEFT_BOTTOM, "one cycle of the note", small(), theme::DIM);
    legend_lr(painter, rect.right_top() + Vec2::new(-4.0, 2.0));
}

/// How much of harmonic `n` a note on `key` keeps at `sample_rate`, from
/// the production table selection (TDD §5.3): 1 up to the lower cutoff, the
/// blend weight up to the upper one, 0 above, times the fundamental's own
/// mask.
pub fn harmonic_mask(sample_rate: f64, key: u8, n: usize) -> f32 {
    if !(sample_rate > 0.0) {
        return 0.0;
    }
    let blend = MipBlend::for_frequency(key_hz(key as f64) / sample_rate);
    let kept = if n <= CUTOFFS[blend.lower] {
        1.0
    } else if n <= CUTOFFS[blend.upper] {
        blend.weight
    } else {
        0.0
    };
    (kept * blend.taper) as f32
}

/// The bar of harmonic `n` (`1…45`) of `channel` in `rect` for an amplitude
/// of `amplitude` at full height `range`: the two channels stand side by
/// side in the harmonic's slot, growing from the bottom.
pub fn harmonic_bar(rect: Rect, n: usize, channel: usize, amplitude: f32, range: f32) -> Rect {
    let slot = rect.width() / SHELLS as f32;
    let bar = ((slot - 2.0) * 0.5).clamp(1.0, 12.0);
    let left = rect.left() + slot * (n as f32 - 1.0) + (slot - 2.0 * bar) * 0.5 + channel as f32 * bar;
    let height = rect.height() * (amplitude / range).clamp(0.0, 1.0);
    Rect::from_min_max(Pos2::new(left, rect.bottom() - height), Pos2::new(left + bar - 0.5, rect.bottom()))
}

/// Draws the frame's harmonic amplitudes, both channels, at full height
/// `range`, and under them the harmonics a note keeps at `sample_rate`
/// (when it is known) for the keys of [`MASK_KEYS`].
pub fn paint_spectrum(painter: &egui::Painter, rect: Rect, frame: &FieldFrame, range: f32, sample_rate: Option<f32>) {
    painter.rect_filled(rect, 4.0, theme::PANEL);
    let mask_height = if sample_rate.is_some() { MASK_KEYS.len() as f32 * 7.0 + 2.0 } else { 0.0 };
    let inner = Rect::from_min_max(rect.left_top() + Vec2::new(22.0, 14.0), rect.right_bottom() - Vec2::new(6.0, 13.0 + mask_height));
    painter.line_segment([inner.left_bottom(), inner.right_bottom()], Stroke::new(1.0, theme::RAISED));
    for n in 1..=SHELLS {
        for (channel, colour) in [(0, theme::LEFT), (1, theme::RIGHT)] {
            let bar = harmonic_bar(inner, n, channel, frame.shell(channel, n), range);
            if bar.height() > 0.0 {
                painter.rect_filled(bar, 0.0, colour);
            }
        }
    }
    let slot = inner.width() / SHELLS as f32;
    for n in [1usize, 15, 30, 45] {
        painter.text(
            Pos2::new(inner.left() + slot * (n as f32 - 0.5), inner.bottom() + 1.0),
            Align2::CENTER_TOP,
            n.to_string(),
            small(),
            theme::DIM,
        );
    }
    painter.text(
        rect.left_top() + Vec2::new(6.0, 2.0),
        Align2::LEFT_TOP,
        format!("amplitude, top = {}", range_text(range)),
        small(),
        theme::DIM,
    );
    legend_lr(painter, rect.right_top() + Vec2::new(-4.0, 2.0));
    if let Some(rate) = sample_rate {
        let top = inner.bottom() + 13.0;
        for (row, (key, name)) in MASK_KEYS.iter().enumerate() {
            let y = top + row as f32 * 7.0;
            painter.text(Pos2::new(rect.left() + 4.0, y + 2.5), Align2::LEFT_CENTER, *name, FontId::monospace(8.0), theme::DIM);
            for n in 1..=SHELLS {
                let kept = harmonic_mask(rate as f64, *key, n);
                let cell =
                    Rect::from_min_size(Pos2::new(inner.left() + slot * (n as f32 - 1.0) + 0.5, y), Vec2::new((slot - 1.0).max(1.0), 5.0));
                painter.rect_filled(cell, 0.0, if kept > 0.0 { theme::TEXT.gamma_multiply(0.25 + 0.6 * kept) } else { theme::RAISED });
            }
        }
    }
}

/// Where tile `i` of the 4×4 grid is in `rect`: columns left to right, rows
/// from the bottom, as in the field picture.
pub fn tile_rect(rect: Rect, i: usize) -> Rect {
    let (col, row) = ((i % TILE_AXIS) as f32, (i / TILE_AXIS) as f32);
    let (w, h) = (rect.width() / TILE_AXIS as f32, rect.height() / TILE_AXIS as f32);
    Rect::from_min_size(Pos2::new(rect.left() + col * w, rect.bottom() - (row + 1.0) * h), Vec2::new(w, h)).shrink(1.0)
}

/// Draws the sixteen tiles of the frame: activity (bar and number), the
/// change of the last tick (bar and number), the resonator's frequency
/// ratio, and a rank on the most active ones.
pub fn paint_colony(painter: &egui::Painter, rect: Rect, frame: &FieldFrame, ratios: &[f64; TILES], top: &[usize]) {
    painter.rect_filled(rect, 4.0, theme::PANEL);
    let accent = theme::accent(mor_core::params::Mode::Colony);
    for i in 0..TILES {
        let tile = tile_rect(rect.shrink(2.0), i);
        let rank = top.iter().position(|t| *t == i);
        painter.rect_filled(tile, 2.0, theme::BG);
        let (activity, delta) = (frame.tile(i).clamp(0.0, 1.0), frame.tile_delta(i));
        let bars = tile.shrink(2.0);
        let level = Rect::from_min_max(
            Pos2::new(bars.left(), bars.bottom() - bars.height() * activity),
            Pos2::new(bars.left() + 5.0, bars.bottom()),
        );
        painter.rect_filled(level, 0.0, accent);
        let change = (delta / DELTA_FULL).clamp(0.0, 1.0);
        let moved = Rect::from_min_max(
            Pos2::new(bars.left() + 7.0, bars.bottom() - bars.height() * change),
            Pos2::new(bars.left() + 9.0, bars.bottom()),
        );
        painter.rect_filled(moved, 0.0, theme::TEXT);
        let x = bars.left() + 13.0;
        let roomy = tile.height() >= 30.0;
        let line = if roomy { (tile.height() - 4.0) / 3.0 } else { (tile.height() - 4.0) / 2.0 }.min(11.0);
        let font = FontId::monospace(if tile.width() >= 62.0 { 9.5 } else { 8.5 });
        painter.text(Pos2::new(x, bars.top()), Align2::LEFT_TOP, format!("a {activity:.3}"), font.clone(), theme::TEXT);
        painter.text(Pos2::new(x, bars.top() + line), Align2::LEFT_TOP, format!("Δ {delta:.4}"), font.clone(), theme::DIM);
        if roomy {
            painter.text(Pos2::new(x, bars.top() + 2.0 * line), Align2::LEFT_TOP, format!("×{:.2}", ratios[i]), font, theme::DIM);
        }
        if let Some(rank) = rank {
            painter.rect_stroke(tile, 2.0, Stroke::new(1.5, accent), egui::StrokeKind::Inside);
            painter.text(
                tile.right_top() + Vec2::new(-3.0, 1.0),
                Align2::RIGHT_TOP,
                format!("{}", rank + 1),
                FontId::monospace(9.0),
                accent,
            );
        }
    }
}

/// The tile of the 4×4 grid drawn in `rect` that `pos` is in.
pub fn tile_at(rect: Rect, pos: Pos2) -> Option<usize> {
    let grid = rect.shrink(2.0);
    if !grid.contains(pos) {
        return None;
    }
    let col = (((pos.x - grid.left()) / grid.width() * TILE_AXIS as f32) as usize).min(TILE_AXIS - 1);
    let row = (((grid.bottom() - pos.y) / grid.height() * TILE_AXIS as f32) as usize).min(TILE_AXIS - 1);
    Some(row * TILE_AXIS + col)
}

/// The vertical range the scope is drawn at for these frames.
pub fn scope_range(frames: &[[f32; 2]]) -> f32 {
    zoom_range(frames.iter().fold(0.0f32, |p, f| p.max(f[0].abs()).max(f[1].abs())))
}

/// One channel of the scope as a polyline in `rect`: `±range` of full scale
/// is the full height, the oldest frame is on the left.
pub fn scope_points(frames: &[[f32; 2]], channel: usize, range: f32, rect: Rect) -> Vec<Pos2> {
    let n = frames.len().max(2);
    frames
        .iter()
        .enumerate()
        .map(|(i, f)| {
            Pos2::new(
                rect.left() + rect.width() * i as f32 / (n - 1) as f32,
                rect.center().y - (f[channel] / range).clamp(-1.0, 1.0) * rect.height() * 0.5,
            )
        })
        .collect()
}

/// Draws the scope at `±range` of full scale, with the zero line.
pub fn paint_scope(painter: &egui::Painter, rect: Rect, frames: &[[f32; 2]], range: f32) {
    painter.rect_filled(rect, 4.0, theme::PANEL);
    let inner = rect.shrink(4.0);
    painter.line_segment([inner.left_center(), inner.right_center()], Stroke::new(1.0, theme::RAISED));
    if frames.len() > 1 {
        painter.add(egui::Shape::line(scope_points(frames, 1, range, inner), Stroke::new(1.5, theme::RIGHT)));
        painter.add(egui::Shape::line(scope_points(frames, 0, range, inner), Stroke::new(1.5, theme::LEFT)));
    }
    legend_lr(painter, rect.right_top() + Vec2::new(-4.0, 2.0));
}

/// Decibels for a linear level, floored at -90.
pub fn db(x: f32) -> f32 {
    (20.0 * x.max(1.0e-9).log10()).max(-90.0)
}

/// Fill of a level bar for `level`: 0 at -60 dBFS, 1 at full scale.
pub fn bar_fraction(level: f32) -> f32 {
    ((db(level) + 60.0) / 60.0).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plots_are_drawn_at_a_stated_power_of_two_range() {
        assert_eq!(zoom_range(1.0), 1.0);
        assert_eq!(zoom_range(0.51), 1.0);
        assert_eq!(zoom_range(0.5), 0.5);
        assert_eq!(zoom_range(0.1), 0.125);
        assert_eq!(zoom_range(0.0), 1.0 / 64.0);
        assert_eq!((range_text(1.0), range_text(0.125)), ("1".to_owned(), "1/8".to_owned()));
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(256.0, 100.0));
        let p = wave_points(|m| if m == 64 { 0.25 } else { 0.0 }, 0.25, rect);
        assert_eq!(p.len(), TABLE + 1);
        assert_eq!((p[0], p[64], p[256]), (Pos2::new(0.0, 50.0), Pos2::new(64.0, 0.0), Pos2::new(256.0, 50.0)));
        // Above the range is drawn at the edge, never beyond it.
        assert_eq!(wave_points(|_| -9.0, 1.0, rect)[3].y, 100.0);
    }

    #[test]
    fn bars_tiles_and_scope_geometry() {
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(450.0, 100.0));
        let l = harmonic_bar(rect, 1, 0, 0.5, 1.0);
        let r = harmonic_bar(rect, 1, 1, 0.25, 1.0);
        assert_eq!((l.left(), l.top(), l.bottom()), (1.0, 50.0, 100.0));
        assert_eq!((r.left(), r.top()), (5.0, 75.0));
        assert!(l.right() <= r.left(), "the channels stand side by side");
        assert!(harmonic_bar(rect, 45, 1, 9.0, 1.0).right() <= 450.0);
        assert_eq!(harmonic_bar(rect, 45, 1, 9.0, 1.0).top(), 0.0, "above the range is the full height");
        assert_eq!(harmonic_bar(rect, 3, 0, 0.0, 1.0).height(), 0.0);
        // Tile 0 is bottom left, tile 3 bottom right, tile 12 top left: the field's own orientation.
        let grid = Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 200.0));
        assert_eq!(tile_rect(grid, 0), Rect::from_min_max(Pos2::new(1.0, 151.0), Pos2::new(99.0, 199.0)));
        assert_eq!(tile_rect(grid, 3).left(), 301.0);
        assert_eq!(tile_rect(grid, 12).top(), 1.0);
        // And back: the tile under a point (the painter draws the grid two points inside its picture).
        for i in 0..TILES {
            assert_eq!(tile_at(grid, tile_rect(grid.shrink(2.0), i).center()), Some(i));
        }
        assert_eq!(tile_at(grid, Pos2::new(-5.0, 10.0)), None);
        let frames = [[0.0, 1.0], [1.0, -1.0], [-1.0, 0.0]];
        let small = Rect::from_min_size(Pos2::ZERO, egui::vec2(100.0, 50.0));
        assert_eq!(scope_points(&frames, 0, 1.0, small), vec![Pos2::new(0.0, 25.0), Pos2::new(50.0, 0.0), Pos2::new(100.0, 50.0)]);
        assert_eq!(scope_range(&[[0.06, -0.1]]), 0.125);
        assert_eq!(scope_range(&[]), 1.0 / 64.0);
        assert_eq!(bar_fraction(1.0), 1.0);
        assert_eq!(bar_fraction(0.0), 0.0);
        assert!((bar_fraction(0.031_622_776) - 0.5).abs() < 1e-4, "-30 dBFS is half the bar");
    }

    #[test]
    fn the_harmonic_mask_is_the_production_table_selection() {
        // A3 at 48 kHz: 0.48·48000/220 = 104.7 harmonics fit; the 64-harmonic
        // table is blended in over the 32-harmonic one by log2(104.7/64).
        let w = (0.48f64 * 48_000.0 / 220.0 / 64.0).log2() as f32;
        assert_eq!(harmonic_mask(48_000.0, 57, 32), 1.0);
        assert!((harmonic_mask(48_000.0, 57, 33) - w).abs() < 1e-6 && w > 0.7 && w < 0.72);
        // A7 (3520 Hz): 6.5 fit; 2 in full, 3 and 4 partly, none above.
        assert_eq!(harmonic_mask(48_000.0, 105, 2), 1.0);
        assert!(harmonic_mask(48_000.0, 105, 4) > 0.0 && harmonic_mask(48_000.0, 105, 4) < 1.0);
        assert_eq!(harmonic_mask(48_000.0, 105, 5), 0.0);
        // A higher sample rate keeps more.
        assert!(harmonic_mask(96_000.0, 105, 8) > 0.0);
        assert_eq!(harmonic_mask(0.0, 57, 1), 0.0);
    }
}
