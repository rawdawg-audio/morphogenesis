//! The data behind the field view and the scope.
//!
//! * [`Feed`] takes what the audio thread published into the [`Telemetry`]
//!   rings: frames of the actual field and the actual output. It keeps the
//!   newest frame and the newest [`SCOPE_FRAMES`] output frames. The editor
//!   draws that frame and nothing else: it has no solver, and nothing here
//!   depends on the time of the user interface.
//! * Before the audio thread has published anything, the frame is
//!   [`mor_core::engine::preview_frame`]: the initial field of the current
//!   patch, prepared by the production engine and marked as a preview.
//! * [`Layer`], [`palette`] and [`render`] turn a frame into the picture;
//!   [`overlay`] places the seed patches, the injections and the scan paths
//!   of that same frame on it. All of it is plain arithmetic that the tests
//!   check against the engine.

use egui::{Color32, Pos2, Rect};
use mor_core::engine::preview_frame;
use mor_core::field::injection::MARKS;
use mor_core::field::seed::patches;
use mor_core::field::N;
use mor_core::params::{ParamValues, ScanPath};
use mor_core::readout::colony::TILES;
use mor_core::readout::q_of;
use mor_core::readout::scan::{next_path, MovedShape, PathMotion, PathShapes, STEREO_OFFSET};
use mor_core::readout::telemetry::{at, flags, FieldFrame};
use mor_core::rt::{Telemetry, SCOPE_RING};
use std::collections::VecDeque;
use std::sync::OnceLock;

/// Output frames kept for the scope.
pub const SCOPE_FRAMES: usize = 1024;
/// Editor frames without a new field frame after which the field is shown
/// as "audio not running" (about a second and a half at 30 frames a second).
pub const STALE_FRAMES: u32 = 45;
/// Field ticks an injection mark stays visible (four seconds of audio).
pub const MARK_FADE_TICKS: u32 = 240;

/// Which quantity of the field the picture shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Layer {
    /// The reactant `u`.
    U,
    /// The product `v`.
    V,
    /// `q`, what Scan and Spectrum read, at the frame's Field Blend.
    Blend,
    /// The medium of the world that plays (ADR 0009): how far each cell is above rest. Not one of the layers
    /// to choose from: it is what a frame with [`flags::WORLD`] is drawn as.
    Medium,
}

impl Layer {
    pub const ALL: [Layer; 3] = [Layer::U, Layer::V, Layer::Blend];

    pub const fn name(self) -> &'static str {
        match self {
            Layer::U => "U",
            Layer::V => "V",
            Layer::Blend => "Blend q",
            Layer::Medium => "Medium",
        }
    }

    /// The symbol on the scale.
    pub const fn symbol(self) -> &'static str {
        match self {
            Layer::U => "u",
            Layer::V => "v",
            Layer::Blend => "q",
            Layer::Medium => "m",
        }
    }

    pub const fn describe(self) -> &'static str {
        match self {
            Layer::U => "The reactant U, from 0 to 1. Patterns are where it is used up.",
            Layer::V => "The product V. The scale ends at 0.5; anything above is drawn as 0.5.",
            Layer::Blend => "q, the quantity Scan and Spectrum read, from -1 to 1, at the Field Blend of this frame.",
            Layer::Medium => "The excitable medium of the world that plays: how far each cell is above its resting state, from 0 to 1. Grey cells do not conduct.",
        }
    }

    /// The fixed range of the scale. The picture is never rescaled to the data.
    pub const fn range(self) -> (f32, f32) {
        match self {
            Layer::U => (0.0, 1.0),
            Layer::V => (0.0, 0.5),
            Layer::Blend => (-1.0, 1.0),
            Layer::Medium => (0.0, 1.0),
        }
    }

    /// The value of cell `(x, y)` of `frame` on this layer.
    pub fn value(self, frame: &FieldFrame, x: usize, y: usize) -> f32 {
        match self {
            Layer::U => frame.u(x, y),
            Layer::V => frame.v(x, y),
            Layer::Blend => q_of(frame.u(x, y) as f64, frame.v(x, y) as f64, frame.f(at::BLEND) as f64) as f32,
            // A world's frame carries the medium in the `v` cells (and where it conducts in the `u` cells).
            Layer::Medium => frame.v(x, y),
        }
    }

    /// Where `value` is on the scale, `0..=1` (clamped; not a number is 0).
    pub fn position(self, value: f32) -> f32 {
        let (lo, hi) = self.range();
        let t = (value - lo) / (hi - lo);
        if t.is_nan() {
            0.0
        } else {
            t.clamp(0.0, 1.0)
        }
    }

    /// The value at scale position `t`.
    pub fn value_at(self, t: f32) -> f32 {
        let (lo, hi) = self.range();
        lo + t * (hi - lo)
    }
}

/// Steps of the palette.
pub const PALETTE_STEPS: usize = 256;

/// OKLCH to 8-bit sRGB (Ottosson's OKLab matrices), clamped into the gamut.
fn oklch(l: f64, c: f64, hue_degrees: f64) -> Color32 {
    let h = hue_degrees.to_radians();
    let (a, b) = (c * h.cos(), c * h.sin());
    let l_ = (l + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let m_ = (l - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let s_ = (l - 0.089_484_177_5 * a - 1.291_485_548 * b).powi(3);
    let linear = [
        4.076_741_662_1 * l_ - 3.307_711_591_3 * m_ + 0.230_969_929_2 * s_,
        -1.268_438_004_6 * l_ + 2.609_757_401_1 * m_ - 0.341_319_396_5 * s_,
        -0.004_196_086_3 * l_ - 0.703_418_614_7 * m_ + 1.707_614_701 * s_,
    ];
    let encode = |x: f64| {
        let x = x.clamp(0.0, 1.0);
        let y = if x <= 0.003_130_8 { 12.92 * x } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 };
        (y * 255.0).round() as u8
    };
    Color32::from_rgb(encode(linear[0]), encode(linear[1]), encode(linear[2]))
}

fn lut() -> &'static [Color32; PALETTE_STEPS] {
    static LUT: OnceLock<[Color32; PALETTE_STEPS]> = OnceLock::new();
    LUT.get_or_init(|| {
        std::array::from_fn(|i| {
            let t = i as f64 / (PALETTE_STEPS - 1) as f64;
            // One hue; lightness rises evenly, so equal steps of the value
            // look like equal steps; the low end recedes into the dark surface.
            // The chroma curve is chosen so that all 256 steps are different
            // 8-bit colours of strictly rising luminance (checked below).
            oklch(0.16 + 0.80 * t, 0.03 + 0.11 * (std::f64::consts::PI * t).sin(), 250.0)
        })
    })
}

/// Palette step of scale position `t` (`0..=1`).
pub fn palette_step(t: f32) -> usize {
    let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
    (t * (PALETTE_STEPS - 1) as f32).round() as usize
}

/// The colour of scale position `t` (`0..=1`): one blue hue from nearly the
/// editor's background (low) to nearly white (high), with evenly rising
/// perceptual lightness. Display only: nothing reads it back.
pub fn palette(t: f32) -> Color32 {
    lut()[palette_step(t)]
}

/// The scale position a palette colour stands for: the inverse of
/// [`palette`] to within half a step. `None` for a colour that is not in
/// the palette.
pub fn palette_position(colour: Color32) -> Option<f32> {
    lut().iter().position(|c| *c == colour).map(|i| i as f32 / (PALETTE_STEPS - 1) as f32)
}

/// Index into the picture of cell `(x, y)`: the picture's rows run from the
/// top, the field's `y` grows upwards.
pub const fn pixel_index(x: usize, y: usize) -> usize {
    (N - 1 - y) * N + x
}

/// A cell of a world's medium that does not conduct (a wall): a grey that is not on the palette.
pub const WALL: Color32 = Color32::from_rgb(92, 96, 110);

/// The layer `frame` is drawn on when the user chose `chosen`: a world's frame is its medium.
pub fn layer_for(frame: &FieldFrame, chosen: Layer) -> Layer {
    if frame.has(flags::WORLD) {
        Layer::Medium
    } else {
        chosen
    }
}

/// The picture of `frame` on `layer`: `N × N` colours, top row first.
pub fn render(frame: &FieldFrame, layer: Layer, out: &mut Vec<Color32>) {
    out.clear();
    out.reserve(N * N);
    for row in 0..N {
        let y = N - 1 - row;
        for x in 0..N {
            out.push(if layer == Layer::Medium && frame.u(x, y) == 0.0 { WALL } else { palette(layer.position(layer.value(frame, x, y))) });
        }
    }
}

/// Where cell coordinate `(cx, cy)` is in the picture `rect`. Cell `x`
/// covers the square `[x, x + 1)` and its value sits in the middle of it, so
/// coordinate `x` is half a cell in; `y` grows upwards; both wrap.
pub fn cell_pos(rect: Rect, cx: f64, cy: f64) -> Pos2 {
    let n = N as f64;
    let fx = (cx + 0.5).rem_euclid(n) / n;
    let fy = (cy + 0.5).rem_euclid(n) / n;
    Pos2::new(rect.left() + rect.width() * fx as f32, rect.bottom() - rect.height() * fy as f32)
}

/// The length of `cells` grid cells in the picture `rect`.
pub fn cells_px(rect: Rect, cells: f64) -> f32 {
    rect.width() * (cells / N as f64) as f32
}

/// One injection of the frame, as the overlay shows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarkView {
    /// Centre in cell coordinates.
    pub x: f32,
    pub y: f32,
    /// Radius in cells.
    pub radius: f32,
    /// Peak fraction `amount · velocity`, `0..=1`.
    pub amount: f32,
    /// Field ticks between the note and the frame.
    pub age: u32,
    /// `1` when new, falling to `0` at [`MARK_FADE_TICKS`].
    pub fade: f32,
}

/// The injections of `frame` that are younger than [`MARK_FADE_TICKS`],
/// newest first. Age is counted in the frame's own field ticks.
pub fn mark_views(frame: &FieldFrame) -> Vec<MarkView> {
    let now = frame.tick() as u32;
    let mut out: Vec<MarkView> = (0..MARKS)
        .filter_map(|i| {
            let (x, y, radius, amount, tick) = frame.mark(i);
            let age = now.wrapping_sub(tick);
            (amount > 0.0 && age < MARK_FADE_TICKS).then(|| MarkView {
                x,
                y,
                radius,
                amount,
                age,
                fade: 1.0 - age as f32 / MARK_FADE_TICKS as f32,
            })
        })
        .collect();
    out.sort_by_key(|m| m.age);
    out
}

/// How the audio thread bent, turned and cross-read the path on the frame's tick (ADR 0006).
pub fn path_motion(frame: &FieldFrame) -> PathMotion {
    PathMotion {
        morph: frame.f(at::PATH_MORPH) as f64,
        angle: frame.f(at::PATH_ANGLE) as f64,
        cross: frame.f(at::PROBE_CROSS) as f64,
        probe_x: frame.f(at::PROBE_X) as f64,
        probe_y: frame.f(at::PROBE_Y) as f64,
    }
}

/// The 256 points of the frame's path around `(x, y)`, in field fractions
/// (not wrapped): the shape as the audio thread moved it, by the same
/// code the readout uses.
fn path_around(shapes: &PathShapes, frame: &FieldFrame, x: f64, y: f64) -> Vec<(f64, f64)> {
    let path = ScanPath::from_plain(frame.word(at::PATH) as f64);
    let r = frame.f(at::SCAN_RADIUS) as f64;
    let moved = MovedShape::new(path, &path_motion(frame));
    let (from, to) = (shapes.of(path), shapes.of(next_path(path)));
    from.iter()
        .zip(to.iter())
        .map(|(a, b)| {
            let p = moved.blend(*a, *b);
            (x + r * p.0, y + r * p.1)
        })
        .collect()
}

/// The two closed scan paths of `frame`, left then right, as 256 points in
/// field fractions (not wrapped): the frame's path, centre and radius, the
/// centres `STEREO_OFFSET · Width` apart either way (TDD §5.1), bent and
/// turned as the frame says (ADR 0006). The centre and the radius in a
/// frame are already the moved ones.
pub fn scan_paths(shapes: &PathShapes, frame: &FieldFrame) -> [Vec<(f64, f64)>; 2] {
    let (x, y) = (frame.f(at::SCAN_X) as f64, frame.f(at::SCAN_Y) as f64);
    let shift = STEREO_OFFSET * frame.f(at::WIDTH) as f64;
    [-shift, shift].map(|s| path_around(shapes, frame, x + s, y))
}

/// The path of the second probe (ADR 0006), when Probe Cross is above 0:
/// the same shape around its own centre (the left and right probes are the
/// same `STEREO_OFFSET · Width` apart; the middle one is drawn).
pub fn probe_path(shapes: &PathShapes, frame: &FieldFrame) -> Option<Vec<(f64, f64)>> {
    let m = path_motion(frame);
    (m.cross > 0.0).then(|| path_around(shapes, frame, m.probe_x, m.probe_y))
}

/// A closed path given in field fractions as polylines in the picture
/// `rect`. The path wraps with the field: where it crosses an edge the line
/// runs on to the point just outside the picture and a new line comes in
/// from just outside the opposite edge, so every point of the path that is
/// inside the picture is in exactly one polyline, in order, and the two
/// ends at an edge are joined when the lines are clipped to the picture.
pub fn path_runs(rect: Rect, points: &[(f64, f64)]) -> Vec<Vec<Pos2>> {
    let n = N as f64;
    // Position of a wrapped coordinate (cell coordinate plus the half cell), not wrapped again.
    let place = |w: (f64, f64)| Pos2::new(rect.left() + rect.width() * (w.0 / n) as f32, rect.bottom() - rect.height() * (w.1 / n) as f32);
    let mut runs: Vec<Vec<Pos2>> = Vec::new();
    let mut run: Vec<Pos2> = Vec::new();
    let mut last: Option<(f64, f64)> = None;
    for k in 0..=points.len() {
        let Some((fx, fy)) = points.get(k % points.len().max(1)).copied() else { break };
        // The path samples the field at cell coordinate `fraction · N`.
        let wrapped = ((fx * n + 0.5).rem_euclid(n), (fy * n + 0.5).rem_euclid(n));
        if let Some(l) = last {
            // Whole fields the wrapped position jumped by between the two points.
            let jump = (((wrapped.0 - l.0) / n).round() * n, ((wrapped.1 - l.1) / n).round() * n);
            if jump != (0.0, 0.0) {
                run.push(place((wrapped.0 - jump.0, wrapped.1 - jump.1)));
                runs.push(std::mem::take(&mut run));
                run.push(place((l.0 + jump.0, l.1 + jump.1)));
            }
        }
        run.push(place(wrapped));
        last = Some(wrapped);
    }
    runs.push(run);
    runs.retain(|r| r.len() > 1);
    runs
}

/// What is drawn over the picture of a frame, in screen coordinates.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Overlay {
    /// The six patches the field grew from: centre and radius.
    pub seeds: Vec<(Pos2, f32)>,
    /// The frame's injections: centre, radius, and the mark itself.
    pub marks: Vec<(Pos2, f32, MarkView)>,
    /// The scan paths, left and right, as polylines. `None` when Scan is
    /// neither selected nor sounding.
    pub paths: Option<[Vec<Vec<Pos2>>; 2]>,
    /// The second probe's path, when Scan is shown and Probe Cross is above 0.
    pub probe: Option<Vec<Vec<Pos2>>>,
}

/// The overlay of `frame` for the picture at `rect`.
pub fn overlay(rect: Rect, frame: &FieldFrame, shapes: &PathShapes, with_paths: bool) -> Overlay {
    Overlay {
        seeds: patches(frame.word(at::SEED) as u16).iter().map(|p| (cell_pos(rect, p.x, p.y), cells_px(rect, p.radius))).collect(),
        marks: mark_views(frame)
            .into_iter()
            .map(|m| (cell_pos(rect, m.x as f64, m.y as f64), cells_px(rect, m.radius as f64), m))
            .collect(),
        paths: with_paths.then(|| scan_paths(shapes, frame).map(|p| path_runs(rect, &p))),
        probe: if with_paths { probe_path(shapes, frame).map(|p| path_runs(rect, &p)) } else { None },
    }
}

/// The `count` tiles with the highest activity in `frame`, most active
/// first (ties: lowest index first). Tiles with no activity are left out.
pub fn most_active(frame: &FieldFrame, count: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..TILES).filter(|i| frame.tile(*i) > 0.0).collect();
    order.sort_by(|a, b| frame.tile(*b).total_cmp(&frame.tile(*a)).then(a.cmp(b)));
    order.truncate(count);
    order
}

/// Where the frame on screen came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The audio thread, within the last [`STALE_FRAMES`] editor frames.
    Live,
    /// The audio thread, but nothing new has arrived for a while: the last
    /// field received.
    Held,
    /// No frame has arrived since the editor opened: the prepared initial
    /// field of the current patch.
    Preview,
}

/// How a status label is coloured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Good,
    Info,
    Neutral,
    Bad,
}

pub const LABEL_EVOLVING: &str = "Evolving";
pub const LABEL_FROZEN: &str = "Frozen";
pub const LABEL_STOPPED: &str = "Stopped (rate 0)";
pub const LABEL_FAULT: &str = "Solver fault";
pub const LABEL_LOW_CONTRAST: &str = "Low contrast";
pub const LABEL_AFTER_GAP: &str = "After a gap";
pub const LABEL_PREVIEW: &str = "Preview of the initial field";
pub const LABEL_HELD: &str = "Audio not running: last field received";
pub const LABEL_WORLD: &str = "World: the picture is its medium";

/// The state labels of a frame with these flags from this source: the
/// label, its tone and what it means. Each label follows one flag exactly;
/// "Evolving" is said only of a live frame that is neither frozen, stopped
/// nor faulted.
pub fn field_labels(frame_flags: u32, source: Source) -> Vec<(&'static str, Tone, &'static str)> {
    let has = |f: u32| frame_flags & f != 0;
    let mut out = Vec::new();
    if has(flags::PREVIEW) {
        out.push((
            LABEL_PREVIEW,
            Tone::Neutral,
            "The audio thread has published no field since this editor opened. This is the field the current patch starts from, prepared by the same engine; nothing is being simulated here.",
        ));
    }
    if source == Source::Held {
        out.push((
            LABEL_HELD,
            Tone::Neutral,
            "The field only advances while the host processes audio. This is the last frame the audio thread sent.",
        ));
    }
    if has(flags::WORLD) {
        out.push((
            LABEL_WORLD,
            Tone::Info,
            "A world plays instead of the three engines. The picture is the audio thread's excitable medium (bright: raised above rest; grey: cells that do not conduct). The numbers beside it are still the chemical field's, which keeps running unheard.",
        ));
    }
    if has(flags::FAULT) {
        out.push((
            LABEL_FAULT,
            Tone::Bad,
            "The solver refused a step and keeps the last good field. Evolution is paused; change Seed (or press Reseed) to start the field again. Please report this.",
        ));
    }
    if has(flags::FROZEN) {
        out.push((
            LABEL_FROZEN,
            Tone::Info,
            "Freeze Field is on: the chemistry is stopped and notes do not inject. The readouts still follow their controls.",
        ));
    }
    if has(flags::STOPPED) {
        out.push((LABEL_STOPPED, Tone::Info, "Evolution Rate is 0: the chemistry is stopped. Notes still disturb the field."));
    }
    if source == Source::Live && !has(flags::FAULT | flags::FROZEN | flags::STOPPED) {
        out.push((LABEL_EVOLVING, Tone::Good, "The audio thread is advancing the field."));
    }
    if has(flags::LOW_CONTRAST) {
        out.push((
            LABEL_LOW_CONTRAST,
            Tone::Neutral,
            "The field is nearly uniform, so Scan and Spectrum have little or nothing to read and may be silent. Not an error: play notes with Injection, change Feed and Kill, or reseed.",
        ));
    }
    if has(flags::AFTER_GAP) {
        out.push((
            LABEL_AFTER_GAP,
            Tone::Neutral,
            "Frames before this one were dropped because the editor did not keep up. The sound is unaffected.",
        ));
    }
    out
}

/// What the editor has taken from the telemetry rings.
#[derive(Debug)]
pub struct Feed {
    frame: FieldFrame,
    scratch: FieldFrame,
    /// Frames taken from the ring since the editor opened.
    received: u64,
    /// Changes whenever the content of `frame` changes.
    serial: u64,
    /// Polls since the last frame arrived.
    since_frame: u32,
    /// The patch the preview in `frame` was prepared for.
    preview_of: Option<ParamValues>,
    scope: VecDeque<[f32; 2]>,
    batch: Vec<[f32; 2]>,
    /// Drop counters at the last poll (`None`: not polled since opening).
    dropped: Option<(u32, u32)>,
    /// Frames received that were the first after a loss.
    gaps: u32,
}

impl Default for Feed {
    fn default() -> Self {
        Feed {
            frame: FieldFrame::new(),
            scratch: FieldFrame::new(),
            received: 0,
            serial: 0,
            since_frame: 0,
            preview_of: None,
            scope: VecDeque::new(),
            batch: Vec::new(),
            dropped: None,
            gaps: 0,
        }
    }
}

impl Feed {
    /// Takes everything published since the last call and keeps the newest
    /// frame. The first call turns publishing on and discards what an
    /// earlier editor left in the rings.
    pub fn poll(&mut self, telemetry: &Telemetry) {
        if self.dropped.is_none() {
            telemetry.set_enabled(true);
            while telemetry.take_frame(&mut self.scratch) {}
            telemetry.drain_scope(|_, _| {});
            self.dropped = Some(telemetry.dropped());
            return;
        }
        self.dropped = Some(telemetry.dropped());
        let mut arrived = false;
        // Bounded: the ring holds a handful of frames.
        for _ in 0..64 {
            if !telemetry.take_frame(&mut self.scratch) {
                break;
            }
            std::mem::swap(&mut self.frame, &mut self.scratch);
            if self.frame.has(flags::AFTER_GAP) {
                self.gaps = self.gaps.saturating_add(1);
            }
            self.received += 1;
            arrived = true;
        }
        if arrived {
            self.serial += 1;
            self.since_frame = 0;
            self.preview_of = None;
        } else {
            self.since_frame = self.since_frame.saturating_add(1);
        }
        self.batch.clear();
        let batch = &mut self.batch;
        telemetry.drain_scope(|l, r| {
            if batch.len() < SCOPE_RING + 1 {
                batch.push([l, r]);
            }
        });
        for f in self.batch.drain(..) {
            if f[0].is_nan() {
                // The marker of a loss: not a frame. Nothing is joined across it.
                self.scope.clear();
                continue;
            }
            if self.scope.len() >= SCOPE_FRAMES {
                self.scope.pop_front();
            }
            self.scope.push_back(f);
        }
    }

    /// `true` if no frame has arrived and the preview on hand is not the one of `values`.
    pub fn wants_preview(&self, values: &ParamValues) -> bool {
        self.received == 0 && self.preview_of.as_ref() != Some(values)
    }

    /// `true` if a preview is on hand.
    pub fn has_preview(&self) -> bool {
        self.received == 0 && self.preview_of.is_some()
    }

    /// Prepares the preview of `values` (the production engine's initial
    /// field, off the audio thread). Does nothing once a frame has arrived.
    pub fn prepare_preview(&mut self, values: &ParamValues) {
        if self.received == 0 {
            preview_frame(values, &mut self.frame);
            self.preview_of = Some(*values);
            self.serial += 1;
        }
    }

    /// The frame to draw, if there is one.
    pub fn frame(&self) -> Option<&FieldFrame> {
        (self.received > 0 || self.preview_of.is_some()).then_some(&self.frame)
    }

    pub fn source(&self) -> Source {
        if self.received == 0 {
            Source::Preview
        } else if self.since_frame < STALE_FRAMES {
            Source::Live
        } else {
            Source::Held
        }
    }

    /// Changes whenever the frame to draw changes.
    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// Frames taken from the audio thread since the editor opened.
    pub fn received(&self) -> u64 {
        self.received
    }

    /// The newest output frames, oldest first.
    pub fn scope(&self) -> &VecDeque<[f32; 2]> {
        &self.scope
    }

    /// Frames received that were the first after a loss.
    pub fn gaps(&self) -> u32 {
        self.gaps
    }

    /// Field frames the audio thread could not publish because the ring was
    /// full, as of the last poll.
    pub fn frames_dropped(&self) -> u32 {
        self.dropped.map_or(0, |d| d.0)
    }

    /// The editor is closing: publishing stops.
    pub fn close(&mut self, telemetry: &Telemetry) {
        telemetry.set_enabled(false);
        *self = Feed { gaps: self.gaps, ..Feed::default() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mor_core::field::injection::key_position;

    fn luma(c: Color32) -> f32 {
        0.2126 * c.r() as f32 + 0.7152 * c.g() as f32 + 0.0722 * c.b() as f32
    }

    #[test]
    fn the_palette_is_one_ramp_that_only_gets_lighter_and_can_be_read_back() {
        let steps: Vec<Color32> = (0..PALETTE_STEPS).map(|i| palette(i as f32 / 255.0)).collect();
        for pair in steps.windows(2) {
            assert!(luma(pair[1]) > luma(pair[0]), "{:?} -> {:?}", pair[0], pair[1]);
            // One hue: blue is never below red.
            assert!(pair[1].b() >= pair[1].r());
        }
        assert!(luma(steps[0]) < 25.0 && luma(steps[255]) > 225.0, "{:?} … {:?}", steps[0], steps[255]);
        for (i, c) in steps.iter().enumerate() {
            assert_eq!(palette_position(*c), Some(i as f32 / 255.0), "every step is its own colour");
        }
        assert_eq!(palette_position(Color32::from_rgb(255, 0, 0)), None);
        assert_eq!(palette(-3.0), steps[0]);
        assert_eq!(palette(7.0), steps[255]);
        assert_eq!(palette(f32::NAN), steps[0]);
    }

    #[test]
    fn layers_have_fixed_bounded_scales() {
        assert_eq!((Layer::U.position(0.0), Layer::U.position(1.0), Layer::U.position(0.25)), (0.0, 1.0, 0.25));
        assert_eq!((Layer::V.position(0.25), Layer::V.position(0.9)), (0.5, 1.0), "V above 0.5 is drawn as 0.5");
        assert_eq!((Layer::Blend.position(-1.0), Layer::Blend.position(0.0), Layer::Blend.position(1.0)), (0.0, 0.5, 1.0));
        assert_eq!(Layer::U.position(f32::NAN), 0.0);
        for layer in Layer::ALL {
            let (lo, hi) = layer.range();
            assert_eq!((layer.value_at(0.0), layer.value_at(1.0)), (lo, hi));
        }
    }

    #[test]
    fn the_picture_and_the_overlay_use_one_geometry() {
        let rect = Rect::from_min_size(Pos2::new(100.0, 50.0), egui::vec2(640.0, 640.0));
        // Cell (0, 0) is the bottom-left square; its sample point is its middle.
        assert_eq!(cell_pos(rect, 0.0, 0.0), Pos2::new(105.0, 685.0));
        assert_eq!(cell_pos(rect, 63.0, 63.0), Pos2::new(735.0, 55.0));
        // Coordinates wrap with the field.
        assert_eq!(cell_pos(rect, 64.0, -1.0), cell_pos(rect, 0.0, 63.0));
        assert_eq!(cells_px(rect, 4.0), 40.0);
        assert_eq!((pixel_index(0, 63), pixel_index(63, 63), pixel_index(0, 0)), (0, 63, 63 * 64));
        // A key's place is inside the picture.
        let (kx, ky) = key_position(60);
        assert!(rect.contains(cell_pos(rect, kx, ky)));
    }

    #[test]
    fn a_path_that_crosses_an_edge_is_cut_there_and_one_that_does_not_is_closed() {
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(640.0, 640.0));
        let shapes = PathShapes::new();
        let circle =
            |cx: f64, r: f64| -> Vec<(f64, f64)> { shapes.of(ScanPath::Circle).iter().map(|(x, y)| (cx + r * x, 0.5 + r * y)).collect() };
        let inside = path_runs(rect, &circle(0.5, 0.3));
        assert_eq!(inside.len(), 1);
        assert_eq!(inside[0].len(), 257, "closed: the first point again at the end");
        assert_eq!(inside[0][0], inside[0][256]);
        let across = path_runs(rect, &circle(0.9, 0.3));
        assert_eq!(across.len(), 3, "it leaves on the right and comes back on the left: three pieces");
        for run in &across {
            for pair in run.windows(2) {
                assert!((pair[0] - pair[1]).length() < 32.0, "no line is drawn across the picture");
            }
            // Each piece runs on to the first point outside, so that the clipped line reaches the edge.
            assert!(run.iter().all(|p| rect.expand(8.0).contains(*p)));
        }
        let inside: Vec<Pos2> = across.iter().flatten().copied().filter(|p| rect.expand(0.01).contains(*p)).collect();
        assert_eq!(inside.len(), 257, "every point of the path, once, and the first again");
        assert_eq!(across.iter().map(|r| r.len()).sum::<usize>(), 257 + 4, "and one point outside at each of the four ends");
        for (m, p) in inside.iter().enumerate() {
            let (fx, fy) = circle(0.9, 0.3)[m % 256];
            assert_eq!(*p, cell_pos(rect, fx * 64.0, fy * 64.0), "point {m}");
        }
    }

    #[test]
    fn labels_follow_the_flags() {
        let names = |f: u32, s: Source| field_labels(f, s).iter().map(|l| l.0).collect::<Vec<_>>();
        assert_eq!(names(0, Source::Live), vec![LABEL_EVOLVING]);
        assert_eq!(names(flags::FROZEN, Source::Live), vec![LABEL_FROZEN]);
        assert_eq!(names(flags::STOPPED, Source::Live), vec![LABEL_STOPPED]);
        assert_eq!(names(flags::FAULT, Source::Live), vec![LABEL_FAULT]);
        assert_eq!(names(flags::LOW_CONTRAST, Source::Live), vec![LABEL_EVOLVING, LABEL_LOW_CONTRAST]);
        assert_eq!(names(flags::AFTER_GAP, Source::Live), vec![LABEL_EVOLVING, LABEL_AFTER_GAP]);
        assert_eq!(names(flags::PREVIEW, Source::Preview), vec![LABEL_PREVIEW]);
        assert_eq!(names(flags::PREVIEW | flags::FROZEN, Source::Preview), vec![LABEL_PREVIEW, LABEL_FROZEN]);
        assert_eq!(names(flags::WORLD | flags::FROZEN, Source::Live), vec![LABEL_WORLD, LABEL_FROZEN]);
        assert_eq!(names(flags::WORLD, Source::Live), vec![LABEL_WORLD, LABEL_EVOLVING]);
        assert_eq!(names(0, Source::Held), vec![LABEL_HELD], "a field nobody advances is not called evolving");
        assert_eq!(field_labels(flags::LOW_CONTRAST, Source::Live)[1].1, Tone::Neutral, "low contrast is not an error");
        assert_eq!(field_labels(flags::FAULT, Source::Live)[0].1, Tone::Bad);
    }
}
