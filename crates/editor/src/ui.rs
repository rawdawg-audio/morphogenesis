//! The editor's widgets and behaviour, independent of any window system.
//!
//! [`EditorUi::draw`] is a plain egui function: the embedded window calls it
//! every frame, and the tests drive the very same function with real pointer
//! and keyboard input.
//!
//! The editor keeps no copy of the patch. Every frame it reads the values
//! from the [`HostPort`], so host automation and state restores show up by
//! themselves and nothing can be echoed back. Everything it shows as live
//! (the field, the readouts, the scope, the meters) came from the audio
//! thread through the port. The one picture that did not, the initial field
//! shown before the audio thread has published anything, is prepared by the
//! production engine and labelled as a preview. The editor has no solver,
//! nothing it draws moves with the time of the user interface, and it
//! changes the sound only through the port.

use crate::field_view::{self, Feed, Layer, Overlay, Source, Tone};
use crate::library::{self, LibraryError};
use crate::port::HostPort;
use crate::theme;
use crate::views;
use egui::{Color32, Rect, RichText, Sense, Vec2};
use mor_core::engine::{Meter, CEILING_KNEE};
use mor_core::field::{DT, N, TICK_HZ};
use mor_core::params::{Group, Mode, ParamId, ParamValues, ScanPath, DESCRIPTORS, PARAM_COUNT};
use mor_core::presets::{menu, FACTORY, FACTORY_COUNT, MENU_COUNT, WORLD};
use mor_core::readout::colony;
use mor_core::readout::scan::PathShapes;
use mor_core::readout::telemetry::{at, flags, FieldFrame};
use mor_core::state::{Preset, MAX_NAME_BYTES};
use mor_core::voice::{MAX_VOICES, RESIDUALS};
use std::path::PathBuf;

/// Frames without a new meter publish after which telemetry is shown as
/// "audio not running" instead of a stale value.
const STALE_FRAMES: u32 = field_view::STALE_FRAMES;
/// Status text when the plugin refuses an edit.
const QUEUE_FULL: &str = "The plugin is not taking edits right now (its edit queue is full)";
/// Shortest time between two preparations of the preview while a control moves, in seconds.
pub const PREVIEW_INTERVAL: f64 = 0.1;
/// Share of a continuous control's travel one wheel notch moves it.
pub const WHEEL_STEP: f64 = 0.01;
/// The note under the engine selector.
pub const NEXT_NOTE: &str = "Applies to the next note; sounding notes keep their engine";
/// The note under the Scan view.
pub const SCAN_TARGET_NOTE: &str = "Target readout; audio ramps to it over one tick";
/// The note under the Spectrum view.
pub const SPECTRUM_NOTE: &str = "Harmonic amplitudes measured from the field: the same for every note";
/// The note under the Colony view.
pub const COLONY_NOTE: &str = "Sixteen regions: activity a, change Δ of the last tick, resonator ratio ×; numbered: the most active";
/// The note under Pitch Anchor.
pub const ANCHOR_NOTE: &str = "0 = the field alone (may be silent when the field is flat); 1 = a sine at the note";
/// The note under the field.
pub const SNAPSHOT_NOTE: &str = "Snapshot of the audio thread's field; the sound follows one tick later";
/// The note under the World control.
pub const WORLD_NOTE: &str = "Off: the three engines play. A world is heard instead of them: one body, one pitch (the last key)";
/// What a preset holds.
pub const RECIPE_NOTE: &str = "A preset is the recipe (the patch), not the grown field: loading one grows the field again from its seed";

/// The chemistry and its clock, in display order.
pub const FIELD: [ParamId; 7] =
    [ParamId::Feed, ParamId::Kill, ParamId::DiffusionU, ParamId::DiffusionRatio, ParamId::Evolution, ParamId::Freeze, ParamId::Seed];
/// The motion clock and the drifts of the chemistry (ADR 0006).
pub const MOTION: [ParamId; 4] = [ParamId::MotionRate, ParamId::DriftFeed, ParamId::DriftKill, ParamId::DriftDiffusion];
/// What a note does to the field: at its start, and again while it is held.
pub const INJECTION: [ParamId; 3] = [ParamId::Injection, ParamId::InjectRadius, ParamId::DisturbRate];
/// The Scan panel.
pub const SCAN: [ParamId; 10] = [
    ParamId::ScanPath,
    ParamId::ScanX,
    ParamId::ScanY,
    ParamId::ScanRadius,
    ParamId::FieldBlend,
    ParamId::ScanOrbit,
    ParamId::ScanSpin,
    ParamId::ScanBreathe,
    ParamId::ScanMorph,
    ParamId::ProbeCross,
];
/// The Spectrum panel.
pub const SPECTRUM: [ParamId; 4] = [ParamId::SpectralTilt, ParamId::SpectrumFocus, ParamId::SpectrumAngle, ParamId::SpectrumSpin];
/// The Colony panel.
pub const COLONY: [ParamId; 3] = [ParamId::ColonyDecay, ParamId::ColonyInharm, ParamId::ColonyExcite];
/// Stereo and pitch reference.
pub const SPACE: [ParamId; 2] = [ParamId::Width, ParamId::Anchor];
/// The envelope and the level, in the bottom strip.
pub const STRIP: [ParamId; 6] = [ParamId::Attack, ParamId::Decay, ParamId::Sustain, ParamId::Release, ParamId::Velocity, ParamId::OutputDb];

/// Every parameter that is edited with a slider and a value field.
pub fn sliders() -> Vec<ParamId> {
    std::iter::once(&ParamId::World)
        .chain(FIELD.iter())
        .chain(MOTION.iter())
        .chain(INJECTION.iter())
        .chain(SCAN.iter())
        .chain(SPECTRUM.iter())
        .chain(COLONY.iter())
        .chain(SPACE.iter())
        .chain(STRIP.iter())
        .copied()
        .filter(|id| !matches!(id, ParamId::Freeze | ParamId::ScanPath))
        .collect()
}

/// What `mode`'s own controls say when it is, or is not, the engine of the next note.
pub fn engine_only_note(mode: Mode, selected: Mode) -> String {
    if mode == selected {
        format!("the next note plays {}", mode.name())
    } else {
        format!("affects {} notes only", mode.name())
    }
}

/// Widths of one control row.
#[derive(Clone, Copy)]
struct Metrics {
    label: f32,
    slider: f32,
}

/// Width of a value field.
const VALUE_W: f32 = 66.0;
/// Width of the scale next to the field.
const SCALE_W: f32 = 54.0;
/// Narrowest column of controls.
const MIN_COLUMN: f32 = 300.0;
/// Width from which the three columns stand side by side.
const WIDE: f32 = 1000.0;

fn metrics_for(column: f32) -> Metrics {
    let label = 116.0;
    Metrics { label, slider: (column - label - VALUE_W - 22.0).clamp(70.0, 220.0) }
}

/// Editor view state. Holds nothing the plugin needs to persist.
pub struct EditorUi {
    /// Parameter whose slider is being dragged inside a begun gesture.
    dragging: Option<ParamId>,
    /// A drag that a state restore interrupted: ignored until it ends.
    suppressed: Option<ParamId>,
    seen_restores: Option<u32>,
    /// Parameter whose value is being typed, and the text so far.
    editing: Option<ParamId>,
    edit_text: String,
    edit_focus: bool,
    /// Last user-visible message.
    pub status: String,
    /// The message was drawn in the header on this frame (otherwise at the end of the page).
    status_in_header: bool,
    /// The factory preset loaded or recognised most recently: where the
    /// arrows step from, also when the patch was edited since.
    last_factory: Option<usize>,
    library_open: bool,
    save_name: String,
    import_path: String,
    confirm_overwrite: bool,
    /// Folder for user presets (`None`: unavailable).
    pub preset_dir: Option<PathBuf>,
    listing: Vec<(String, PathBuf)>,
    meter: Meter,
    meter_seq: u32,
    meter_stale: u32,
    meter_seen: bool,
    hold_l: f32,
    hold_r: f32,
    hold_pre: f32,
    feed: Feed,
    preview_time: f64,
    shapes: PathShapes,
    layer: Layer,
    /// The readout view on screen.
    tab: Mode,
    /// The engine the tab last followed.
    seen_mode: Option<Mode>,
    texture: Option<egui::TextureHandle>,
    /// The picture of the field as it was last built: `N × N`, top row first.
    pixels: Vec<Color32>,
    /// The frame serial and layer `pixels` was built from.
    drawn: Option<(u64, Layer)>,
    uploads: u64,
    overlay: Option<Overlay>,
    scope: Vec<[f32; 2]>,
    rects: [Option<Rect>; PARAM_COUNT],
    mode_rects: [Option<Rect>; 3],
    path_rects: [Option<Rect>; 3],
    panic_rect: Option<Rect>,
    reseed_rect: Option<Rect>,
    field_rect: Option<Rect>,
    readout_rect: Option<Rect>,
    scope_rect: Option<Rect>,
}

impl Default for EditorUi {
    fn default() -> Self {
        Self::new()
    }
}

fn snapshot_values(port: &dyn HostPort) -> ParamValues {
    ParamValues(std::array::from_fn(|i| port.param(DESCRIPTORS[i].id)))
}

/// How far apart, in normalized units, two values of a continuous parameter
/// may be and still count as the same setting of a factory preset. VST3
/// carries every edit in normalized form, and the way there and back is not
/// exact for the logarithmic parameters (the three times and Resonance
/// Decay); a host that keeps single-precision values adds about 1e-7. A
/// millionth of the range is above both and far below anything a control or
/// its value text can show. (Ported from Attractor 9a332ca.)
pub const SAME_SETTING: f64 = 1.0e-6;

/// `true` if `values` is the patch `preset`: whole-number parameters are
/// equal, the others are the same setting (see [`SAME_SETTING`]).
pub fn same_patch(preset: &ParamValues, values: &ParamValues) -> bool {
    DESCRIPTORS.iter().all(|d| {
        let (a, b) = (preset.get(d.id), values.get(d.id));
        a == b || (!d.is_stepped() && (d.to_normalized(a) - d.to_normalized(b)).abs() <= SAME_SETTING)
    })
}

/// Index in the preset menu (the factory presets, then the worlds) of the
/// preset that `values` is (see [`same_patch`]).
pub fn matching_factory(values: &ParamValues) -> Option<usize> {
    (0..MENU_COUNT).find(|i| menu(*i).is_some_and(|p| same_patch(&p.values(), values)))
}

/// What a menu preset plays, for the header: its engine, or "World".
fn plays(index: usize) -> &'static str {
    match menu(index) {
        Some(p) if p.world() != 0 => "World",
        Some(p) => p.mode().name(),
        None => "",
    }
}

/// The preset the arrows go to in a list of `count` from `last`, the one
/// loaded or recognised most recently. Always its neighbour, whatever has
/// been edited since; with no preset to start from, the first or the last
/// of the list. `None` for an empty list. (Ported from Attractor e3cc681.)
pub fn neighbour(count: usize, last: Option<usize>, forward: bool) -> Option<usize> {
    if count == 0 {
        return None;
    }
    Some(match (last.filter(|i| *i < count), forward) {
        (Some(i), true) => (i + 1) % count,
        (Some(i), false) => (i + count - 1) % count,
        (None, true) => 0,
        (None, false) => count - 1,
    })
}

/// `true` when a button is pressed and released on it. The toolkit does not
/// call it a click if the pointer moved more than a few points meanwhile or
/// the press was a long one: then nothing would happen, without a word. A
/// press that is released outside the button is still taken back.
///
/// Decided from the pointer events themselves: a hand that moves while it
/// clicks often delivers the movement and the release in one frame, and the
/// toolkit then reports neither a click nor a drag. (Ported from Attractor
/// e3cc681.)
fn activated(resp: &egui::Response) -> bool {
    // Sensing the drag too keeps a moving press on this button (and off the scroll area).
    let held = resp.interact(Sense::drag());
    let key = held.id.with("pressed in frame");
    let frame = held.ctx.cumulative_frame_nr();
    let down = held.is_pointer_button_down_on();
    // Only the previous frame counts: a button that was hidden meanwhile is not pressed any more.
    let was_down = held.ctx.data_mut(|d| {
        let last: Option<u64> = d.get_temp(key);
        if down {
            d.insert_temp(key, frame);
        } else if last.is_some() {
            d.remove::<u64>(key);
        }
        last.is_some_and(|l| frame.saturating_sub(l) <= 1)
    });
    if resp.clicked() {
        return true;
    }
    held.ctx.input(|i| {
        let mut on = was_down;
        for event in &i.events {
            if let egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, .. } = event {
                let inside = held.interact_rect.contains(*pos);
                if *pressed {
                    on = inside && held.contains_pointer();
                } else if std::mem::take(&mut on) {
                    return inside;
                }
            }
        }
        false
    })
}

fn tone_colour(tone: Tone) -> Color32 {
    match tone {
        Tone::Good => theme::GOOD,
        Tone::Info => theme::COLD,
        Tone::Neutral => theme::DIM,
        Tone::Bad => theme::HOT,
    }
}

fn small(text: impl Into<String>) -> RichText {
    RichText::new(text).color(theme::DIM).small()
}

/// A short text that stays in one piece when its row wraps.
fn piece(ui: &mut egui::Ui, text: impl Into<String>) -> egui::Response {
    ui.add(egui::Label::new(small(text)).wrap_mode(egui::TextWrapMode::Extend))
}

fn title(ui: &mut egui::Ui, text: &str, colour: Color32) -> egui::Response {
    ui.label(RichText::new(text).color(colour).strong())
}

/// A counter that should stay at zero: dim while it does, loud when it does not.
fn counter(ui: &mut egui::Ui, name: &str, value: u64, loud: Color32, hover: &str) {
    let text = RichText::new(format!("{name} {value}")).color(if value > 0 { loud } else { theme::DIM }).small();
    ui.add(egui::Label::new(text).wrap_mode(egui::TextWrapMode::Extend)).on_hover_text(hover);
}

impl EditorUi {
    pub fn new() -> Self {
        EditorUi {
            dragging: None,
            suppressed: None,
            seen_restores: None,
            editing: None,
            edit_text: String::new(),
            edit_focus: false,
            status: String::new(),
            status_in_header: false,
            last_factory: None,
            library_open: false,
            save_name: String::new(),
            import_path: String::new(),
            confirm_overwrite: false,
            preset_dir: library::user_preset_dir(),
            listing: Vec::new(),
            meter: Meter::default(),
            meter_seq: 0,
            meter_stale: 0,
            meter_seen: false,
            hold_l: 0.0,
            hold_r: 0.0,
            hold_pre: 0.0,
            feed: Feed::default(),
            preview_time: f64::NEG_INFINITY,
            shapes: PathShapes::new(),
            layer: Layer::V,
            tab: Mode::Scan,
            seen_mode: None,
            texture: None,
            pixels: Vec::new(),
            drawn: None,
            uploads: 0,
            overlay: None,
            scope: Vec::new(),
            rects: [None; PARAM_COUNT],
            mode_rects: [None; 3],
            path_rects: [None; 3],
            panic_rect: None,
            reseed_rect: None,
            field_rect: None,
            readout_rect: None,
            scope_rect: None,
        }
    }

    /// The frame the field view of the last draw was built from: the newest
    /// one the audio thread published, or the labelled preview.
    pub fn field_frame(&self) -> Option<&FieldFrame> {
        self.feed.frame()
    }

    /// Where that frame came from.
    pub fn field_source(&self) -> Source {
        self.feed.source()
    }

    /// The quantity the field view shows.
    pub fn field_layer(&self) -> Layer {
        self.layer
    }

    /// The picture of the field as it was last sent to the screen:
    /// `N × N` colours, top row first ([`field_view::pixel_index`]).
    pub fn field_pixels(&self) -> &[Color32] {
        &self.pixels
    }

    /// Times the picture of the field was rebuilt. It is rebuilt when a new
    /// frame arrives or the layer changes, and for no other reason.
    pub fn field_uploads(&self) -> u64 {
        self.uploads
    }

    /// What was drawn over the field in the last draw.
    pub fn field_overlay(&self) -> Option<&Overlay> {
        self.overlay.as_ref()
    }

    /// Where the picture of the field was drawn in the last draw.
    pub fn field_rect(&self) -> Option<Rect> {
        self.field_rect
    }

    /// Frames received from the audio thread since the editor opened.
    pub fn frames_received(&self) -> u64 {
        self.feed.received()
    }

    /// Frames received that were the first after a loss.
    pub fn telemetry_gaps(&self) -> u32 {
        self.feed.gaps()
    }

    /// Field frames the audio thread dropped because the editor was behind.
    pub fn frames_dropped(&self) -> u32 {
        self.feed.frames_dropped()
    }

    /// The readout view on screen.
    pub fn readout_tab(&self) -> Mode {
        self.tab
    }

    /// Where the readout view was drawn in the last draw.
    pub fn readout_rect(&self) -> Option<Rect> {
        self.readout_rect
    }

    /// The output frames the scope of the last frame was drawn from, oldest
    /// first (empty while audio is not running).
    pub fn scope(&self) -> &[[f32; 2]] {
        &self.scope
    }

    /// The parameter currently being dragged, if any.
    pub fn dragging(&self) -> Option<ParamId> {
        self.dragging
    }

    /// Where the main control of `id` was drawn in the last frame: its
    /// slider, its switch, or for Engine and Scan Path the button of the
    /// current value.
    pub fn control_rect(&self, id: ParamId) -> Option<Rect> {
        self.rects[id.index()]
    }

    /// Where the button of `mode` was drawn in the last frame.
    pub fn mode_button_rect(&self, mode: Mode) -> Option<Rect> {
        self.mode_rects[mode.index()]
    }

    /// Where the button of `path` was drawn in the last frame.
    pub fn path_button_rect(&self, path: ScanPath) -> Option<Rect> {
        self.path_rects[path.index()]
    }

    /// Where the Panic button was drawn in the last frame.
    pub fn panic_rect(&self) -> Option<Rect> {
        self.panic_rect
    }

    /// Where the Reseed button was drawn in the last frame.
    pub fn reseed_rect(&self) -> Option<Rect> {
        self.reseed_rect
    }

    /// Where the scope was drawn in the last frame (`None` while it says
    /// that audio is not running).
    pub fn scope_rect(&self) -> Option<Rect> {
        self.scope_rect
    }

    /// The editor is going away, possibly in the middle of a drag: ends the
    /// open gesture so the host is not left waiting for it, and stops the
    /// audio thread publishing pictures nobody looks at.
    pub fn closing(&mut self, port: &dyn HostPort) {
        if let Some(id) = self.dragging.take() {
            port.end(id);
        }
        self.editing = None;
        if let Some(t) = port.telemetry() {
            self.feed.close(t);
        }
    }

    fn poll_meter(&mut self, port: &dyn HostPort) -> bool {
        let Some(reading) = port.meter() else { return false };
        // The counter only moves when the audio thread publishes, so "live"
        // means a publish happened since the last frame that saw one.
        // Visual ballistics only: a held value falls, and is never below
        // the newest real measurement.
        self.hold_l *= 0.93;
        self.hold_r *= 0.93;
        self.hold_pre *= 0.93;
        // No complete reading this time counts as nothing new.
        if let Some((m, seq)) = reading.filter(|(_, seq)| *seq != self.meter_seq) {
            self.meter_seen = true;
            self.meter_seq = seq;
            self.meter_stale = 0;
            self.meter = m;
            self.hold_l = self.hold_l.max(m.peak_l);
            self.hold_r = self.hold_r.max(m.peak_r);
            self.hold_pre = self.hold_pre.max(m.pre_peak);
        } else {
            self.meter_stale = self.meter_stale.saturating_add(1);
        }
        true
    }

    /// Whether real, current audio telemetry is available.
    pub fn meter_live(&self) -> bool {
        self.meter_seen && self.meter_stale < STALE_FRAMES
    }

    /// A state restore replaced the patch: an open drag is over (the host
    /// gets its end), and the rest of that drag is ignored.
    fn follow_restores(&mut self, port: &dyn HostPort) {
        let now = port.restore_generation();
        if self.seen_restores.is_some_and(|seen| seen != now) {
            if let Some(id) = self.dragging.take() {
                port.end(id);
                self.suppressed = Some(id);
            }
            self.editing = None;
            self.withdraw_overwrite();
            self.status = "The host restored a state".into();
        }
        self.seen_restores = Some(now);
    }

    /// A pending "Overwrite" question belongs to the sound it was asked
    /// about. When that sound is replaced as a whole, the next press of the
    /// button must ask again, not put another sound into the file. (Ported
    /// from Attractor eba8936.)
    fn withdraw_overwrite(&mut self) {
        self.confirm_overwrite = false;
    }

    /// One complete gesture: begin, value, end. `false` (and a status
    /// line) if the plugin refused it.
    fn set_once(&mut self, port: &dyn HostPort, id: ParamId, plain: f64) -> bool {
        // The queue can have room for a gesture's begin and end but not for
        // its value: that counts as refused too.
        let rejected = port.rejected_edits();
        let taken = port.begin(id) && {
            port.set(id, plain);
            port.end(id);
            port.rejected_edits() == rejected
        };
        if !taken {
            self.status = QUEUE_FULL.into();
        }
        taken
    }

    /// Applies a whole patch from the editor in one frame: one complete
    /// gesture per parameter that actually changes, in schema order, through
    /// the same port as every other edit. Says what happened in the status
    /// line: `loaded` if every change was taken, otherwise that the patch
    /// was not (or only partly) applied.
    fn apply_patch(&mut self, port: &dyn HostPort, values: &ParamValues, loaded: String) {
        self.withdraw_overwrite();
        let mut refused = 0;
        for d in DESCRIPTORS.iter() {
            if port.param(d.id) != values.get(d.id) && !self.set_once(port, d.id, values.get(d.id)) {
                refused += 1;
            }
        }
        self.status = if refused == 0 { loaded } else { format!("Not loaded completely: {refused} control(s) were refused. {QUEUE_FULL}") };
    }

    /// Takes what the audio thread published and decides what the pictures show.
    fn gather(&mut self, port: &dyn HostPort, time: f64) {
        if let Some(t) = port.telemetry() {
            self.feed.poll(t);
        }
        // Nothing from the audio thread yet: the initial field of the patch
        // as it is now, prepared by the engine itself. It follows the patch,
        // not the clock.
        if self.feed.received() == 0 {
            let values = snapshot_values(port);
            if self.feed.wants_preview(&values) && (!self.feed.has_preview() || time - self.preview_time >= PREVIEW_INTERVAL) {
                self.feed.prepare_preview(&values);
                self.preview_time = time;
            }
        }
        self.scope.clear();
        if self.meter_live() && port.telemetry().is_some() {
            self.scope.extend(self.feed.scope().iter().copied());
        }
        // The readout view follows the engine selector when that changes.
        let mode = Mode::from_plain(port.param(ParamId::Mode));
        if self.seen_mode != Some(mode) {
            self.seen_mode = Some(mode);
            self.tab = mode;
        }
    }

    /// Rebuilds the picture of the field if the frame or the layer changed.
    fn refresh_picture(&mut self, ctx: &egui::Context) {
        let Some(frame) = self.feed.frame() else { return };
        let layer = field_view::layer_for(frame, self.layer);
        let key = (self.feed.serial(), layer);
        if self.drawn == Some(key) && self.texture.is_some() {
            return;
        }
        field_view::render(frame, layer, &mut self.pixels);
        let image = egui::ColorImage::new([N, N], self.pixels.clone());
        match &mut self.texture {
            Some(texture) => texture.set(image, egui::TextureOptions::NEAREST),
            None => self.texture = Some(ctx.load_texture("morphogenesis-field", image, egui::TextureOptions::NEAREST)),
        }
        self.drawn = Some(key);
        self.uploads += 1;
    }

    /// Draws the whole editor.
    pub fn draw(&mut self, ui: &mut egui::Ui, port: &dyn HostPort) {
        theme::apply(ui.ctx());
        self.follow_restores(port);
        let telemetry = self.poll_meter(port);
        let time = ui.input(|i| i.time);
        self.gather(port, time);
        self.rects = [None; PARAM_COUNT];
        self.scope_rect = None;
        self.field_rect = None;
        self.readout_rect = None;
        self.overlay = None;
        egui::Frame::new().fill(theme::BG).inner_margin(8.0).show(ui, |ui| {
            egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                self.header(ui, port);
                ui.separator();
                let width = ui.available_width().max(740.0);
                let height = ui.available_height();
                if width >= WIDE {
                    // Three columns: the field, the shared controls, the engines.
                    let main = (height - 158.0).clamp(380.0, 1100.0);
                    let side = (main - 26.0).min(width - 2.0 * MIN_COLUMN - SCALE_W - 28.0).max(240.0).floor();
                    let column = ((width - side - SCALE_W - 28.0) * 0.5).clamp(MIN_COLUMN, 460.0).floor();
                    let metrics = metrics_for(column);
                    ui.horizontal_top(|ui| {
                        // The field and, under it, what the selected engine reads from it.
                        ui.vertical(|ui| {
                            ui.set_width(side + SCALE_W + 8.0);
                            self.field_panel(ui, port, side);
                            let picture = (main - side - 96.0).clamp(96.0, 300.0);
                            self.readout_panel(ui, port, side + SCALE_W, picture);
                        });
                        ui.vertical(|ui| {
                            ui.set_width(column);
                            self.shared_panel(ui, port, metrics);
                        });
                        ui.vertical(|ui| {
                            ui.set_width(column);
                            self.engine_panels(ui, port, metrics, Mode::ALL.as_slice());
                        });
                    });
                    self.field_status(ui);
                    ui.separator();
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(column);
                            title(ui, "Envelope", theme::ACCENT);
                            self.rows(ui, port, &STRIP[..4], metrics);
                        });
                        ui.vertical(|ui| {
                            ui.set_width(column);
                            title(ui, "Level", theme::ACCENT);
                            self.rows(ui, port, &STRIP[4..], metrics);
                        });
                        ui.vertical(|ui| self.output_panel(ui, port, telemetry));
                    });
                } else {
                    // Reflowed: the field with the shared controls, then the engines, then the strip.
                    let side = (height - 96.0).clamp(220.0, 400.0).min(width * 0.44).floor();
                    let column = (width - side - SCALE_W - 20.0).clamp(MIN_COLUMN, 460.0).floor();
                    let metrics = metrics_for(column);
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| self.field_panel(ui, port, side));
                        ui.vertical(|ui| {
                            ui.set_width(column);
                            self.shared_panel(ui, port, metrics);
                        });
                    });
                    self.field_status(ui);
                    ui.separator();
                    let half = ((width - 12.0) * 0.5).clamp(MIN_COLUMN, 460.0).floor();
                    let metrics = metrics_for(half);
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(half);
                            self.readout_panel(ui, port, half, 132.0);
                            self.engine_panels(ui, port, metrics, &[Mode::Scan]);
                        });
                        ui.vertical(|ui| {
                            ui.set_width(half);
                            self.engine_panels(ui, port, metrics, &[Mode::Spectrum, Mode::Colony]);
                            title(ui, "Envelope", theme::ACCENT);
                            self.rows(ui, port, &STRIP[..4], metrics);
                            title(ui, "Level", theme::ACCENT);
                            self.rows(ui, port, &STRIP[4..], metrics);
                        });
                    });
                    ui.separator();
                    self.output_panel(ui, port, telemetry);
                }
                if self.library_open {
                    ui.separator();
                    self.library(ui, port);
                }
                self.status_line(ui, port, telemetry);
                // Keeps the last row clear of the scroll bar that floats over the bottom edge.
                ui.add_space(12.0);
            });
        });
    }

    fn header(&mut self, ui: &mut egui::Ui, port: &dyn HostPort) {
        let values = snapshot_values(port);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("MORPHOGENESIS").strong().color(theme::ACCENT));

            // Preset selector: previous, chooser, next.
            let count = MENU_COUNT;
            let current = matching_factory(&values);
            if current.is_some() {
                self.last_factory = current;
            }
            let mut pick: Option<usize> = None;
            if activated(&ui.button("<").on_hover_text("Previous factory preset")) {
                pick = neighbour(count, self.last_factory, false);
            }
            let shown = match current.and_then(menu) {
                Some(p) => p.name.to_owned(),
                None => "Custom patch".to_owned(),
            };
            let engine = current.map(|i| format!("  ·  {}", plays(i))).unwrap_or_default();
            ui.label("Preset");
            let combo = egui::ComboBox::from_id_salt("preset")
                .selected_text(format!("{shown}{engine}"))
                .width(220.0)
                .height(460.0)
                .show_ui(ui, |ui| {
                    // Grouped by the engine each preset plays, in menu order within a group.
                    for mode in Mode::ALL {
                        if !FACTORY.iter().any(|p| p.mode() == mode) {
                            continue;
                        }
                        ui.label(RichText::new(format!("{} presets", mode.name())).color(theme::accent(mode)).small());
                        for (i, p) in FACTORY.iter().enumerate().filter(|(_, p)| p.mode() == mode) {
                            if activated(&ui.selectable_label(current == Some(i), p.name).on_hover_text(p.description)) {
                                pick = Some(i);
                                ui.close();
                            }
                        }
                    }
                    // Then the worlds (ADR 0009), one preset each.
                    ui.label(RichText::new("World presets").color(theme::ACCENT).small());
                    for (k, p) in WORLD.iter().enumerate() {
                        let i = FACTORY_COUNT + k;
                        if activated(&ui.selectable_label(current == Some(i), p.name).on_hover_text(p.description)) {
                            pick = Some(i);
                            ui.close();
                        }
                    }
                });
            // The accessible name carries what is selected, so assistive tools (and tests) read it.
            combo.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, format!("Preset: {shown}")));
            // The toolkit opens the list only on what it calls a click itself.
            if !combo.response.clicked() && activated(&combo.response) {
                egui::Popup::toggle_id(ui.ctx(), combo.response.id.with("popup"));
            }
            if activated(&ui.button(">").on_hover_text("Next factory preset")) {
                pick = neighbour(count, self.last_factory, true);
            }
            if let Some((i, p)) = pick.and_then(|i| menu(i).map(|p| (i, p))) {
                self.apply_patch(port, &p.values(), format!("Loaded {}", p.name));
                self.last_factory = Some(i);
            }
            if activated(
                &ui.selectable_label(self.library_open, "Save / Load").on_hover_text(format!("Your own preset files. {RECIPE_NOTE}.")),
            ) {
                self.library_open = !self.library_open;
                if self.library_open {
                    self.refresh_listing();
                }
            }
            if values.world() != 0 {
                ui.label(
                    RichText::new(format!("World: {}", ParamId::World.desc().format_plain(values.world() as f64))).color(theme::ACCENT),
                )
                .on_hover_text(WORLD_NOTE);
            } else {
                ui.label(RichText::new(format!("Next note: {}", values.mode().name())).color(theme::accent(values.mode())))
                    .on_hover_text(NEXT_NOTE);
            }
            let panic = ui
                .add(egui::Button::new(RichText::new("Panic").color(theme::HOT)).min_size(Vec2::new(56.0, 20.0)))
                .on_hover_text("Silence every note now (all sound off). The patch and the field are not changed.");
            self.panic_rect = Some(panic.rect);
            if activated(&panic) {
                port.panic();
                self.status = "Panic: every note was silenced".into();
            }
            // The last message sits in the header, which is always in view: at the bottom of
            // the scrolling page it was cut off by the window's edge at the default size. It
            // is shortened to the room left on the row (the whole text is its tooltip), so a
            // long message never wraps the header and moves everything below it. Where the
            // header has no room (a narrow window), the message stays at the end of the page.
            self.status_in_header = false;
            let room = ui.available_size_before_wrap();
            if !self.status.is_empty() && room.x >= 160.0 {
                // A box of exactly the room that is left: inside it the label can only shorten.
                let status = &self.status;
                ui.allocate_ui_with_layout(Vec2::new(room.x, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(status).color(theme::WARN)).truncate()).on_hover_text(status);
                });
                self.status_in_header = true;
            }
        });
    }

    /// The field: layer switch, the picture with its overlay, the scale.
    fn field_panel(&mut self, ui: &mut egui::Ui, port: &dyn HostPort, side: f32) {
        ui.set_width(side + SCALE_W);
        // A world's frame is drawn as its medium: there is no layer to choose and no scan path to show.
        let medium = self.feed.frame().is_some_and(|f| f.has(flags::WORLD));
        ui.horizontal(|ui| {
            if medium {
                title(ui, "World medium", theme::ACCENT).on_hover_text(Layer::Medium.describe());
                ui.label(small("bright: raised above rest   grey: does not conduct   o notes"));
                return;
            }
            title(ui, "Shared field", theme::ACCENT);
            for layer in Layer::ALL {
                let on = self.layer == layer;
                let resp = ui.selectable_label(on, layer.name()).on_hover_text(layer.describe());
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, format!("Field layer {}", layer.name())));
                if activated(&resp) {
                    self.layer = layer;
                }
            }
            if side >= 300.0 {
                ui.label(small("+ seeds   o notes   — L / - - R path")).on_hover_text(
                    "Crosses: the six patches the field grew from. Rings: where notes disturbed it (size: Injection Radius; strength: dose; they fade over four seconds of field time). Lines: the closed paths Scan reads, left solid and right dashed; they are drawn while Scan is selected or sounding.",
                );
            }
        });
        self.refresh_picture(ui.ctx());
        let (resp, painter) = ui.allocate_painter(Vec2::new(side + SCALE_W, side), Sense::hover());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Field picture"));
        let rect = Rect::from_min_size(resp.rect.min, Vec2::splat(side));
        self.field_rect = Some(rect);
        let scan_sounding = self.meter_live() && self.meter.scan_voices > 0;
        let with_paths = !medium && (Mode::from_plain(port.param(ParamId::Mode)) == Mode::Scan || scan_sounding);
        let (Some(frame), Some(texture)) = (self.feed.frame(), self.texture.as_ref()) else { return };
        let overlay = field_view::overlay(rect, frame, &self.shapes, with_paths);
        views::paint_field(&painter, rect, texture.id(), &overlay);
        self.overlay = Some(overlay);
        let scale = Rect::from_min_max(rect.right_top() + Vec2::new(8.0, 0.0), resp.rect.right_bottom());
        views::paint_scale(&painter, scale, field_view::layer_for(frame, self.layer));
        // The cell under the pointer, in numbers.
        if let Some(pos) = resp.hover_pos().filter(|p| rect.contains(*p)) {
            let x = (((pos.x - rect.left()) / rect.width() * N as f32) as usize).min(N - 1);
            let y = (((rect.bottom() - pos.y) / rect.height() * N as f32) as usize).min(N - 1);
            let text = if !medium {
                format!("cell ({x}, {y})   u {:.4}   v {:.4}   q {:+.4}", frame.u(x, y), frame.v(x, y), Layer::Blend.value(frame, x, y))
            } else if frame.u(x, y) == 0.0 {
                format!("cell ({x}, {y})   does not conduct")
            } else {
                format!("cell ({x}, {y})   raised {:.3}", frame.v(x, y))
            };
            resp.on_hover_text_at_pointer(text);
        }
    }

    /// What the frame on screen says about the field, in words and numbers.
    fn field_status(&mut self, ui: &mut egui::Ui) {
        let Some(frame) = self.feed.frame() else { return };
        let source = self.feed.source();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            for (label, tone, meaning) in field_view::field_labels(frame.flags(), source) {
                ui.add(egui::Label::new(RichText::new(label).color(tone_colour(tone)).strong()).wrap_mode(egui::TextWrapMode::Extend))
                    .on_hover_text(meaning);
            }
            let steps = frame.word(at::STEPS);
            let effective = steps as f64 * DT * TICK_HZ as f64;
            // Each fact stays in one piece: the row wraps between them.
            let fact = |ui: &mut egui::Ui, text: String, hover: &str| {
                ui.add(egui::Label::new(RichText::new(text).color(theme::DIM).small().monospace()).wrap_mode(egui::TextWrapMode::Extend))
                    .on_hover_text(hover);
            };
            fact(ui, format!("model time {:.1}", frame.model_time()), "Model time since this field was started: executed steps × 0.5.");
            fact(ui, format!("F {:.4}  k {:.4}", frame.f(at::FEED), frame.f(at::KILL)), "Feed and Kill as the last field tick used them (smoothed).");
            fact(ui, format!("Du {:.3}  Dv {:.3}", frame.f(at::DU), frame.f(at::DV)), "The two diffusion coefficients as the last field tick used them.");
            fact(
                ui,
                format!("rate {effective:.0} t/s ({steps} steps × 0.5 × 60)"),
                "Effective Evolution Rate of the last tick: substeps × the solver's step × 60 ticks a second. Whole steps: a rate between two whole numbers of steps alternates.",
            );
            fact(ui, format!("tick {}", frame.tick()), "Field ticks (60 per second of audio) since the plugin was prepared or reset.");
            fact(ui, format!("seed {}", frame.word(at::SEED)), "The seed this field grew from.");
            fact(ui, format!("contrast {:.3}", frame.f(at::Q_STD)), "Standard deviation of q over the field: what Scan and Spectrum have to read.");
            fact(
                ui,
                format!("frames dropped {}  gaps {}", self.feed.frames_dropped(), self.feed.gaps()),
                "Pictures of the field the audio thread could not hand over because the editor was behind, and how often the picture jumped because of it. The sound is unaffected.",
            );
            ui.add(egui::Label::new(small(SNAPSHOT_NOTE)).wrap_mode(egui::TextWrapMode::Extend));
        });
    }

    /// Engine, field, injection, stereo and pitch reference.
    fn shared_panel(&mut self, ui: &mut egui::Ui, port: &dyn HostPort, metrics: Metrics) {
        let mode = Mode::from_plain(port.param(ParamId::Mode));
        ui.horizontal(|ui| {
            self.name_label(ui, port, ParamId::Mode, metrics.label);
            for m in Mode::ALL {
                let on = m == mode;
                let colour = theme::accent(m);
                let button = egui::Button::new(RichText::new(m.name()).color(if on { theme::BG } else { colour }).strong())
                    .fill(if on { colour } else { theme::RAISED })
                    .min_size(Vec2::new(54.0, 24.0));
                let resp = ui.add(button).on_hover_text(ParamId::Mode.desc().tooltip);
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, format!("Engine {}", m.name())));
                self.mode_rects[m.index()] = Some(resp.rect);
                if on {
                    self.rects[ParamId::Mode.index()] = Some(resp.rect);
                }
                if activated(&resp) && !on {
                    let _ = self.set_once(port, ParamId::Mode, m.index() as f64);
                }
            }
        });
        ui.label(small(NEXT_NOTE));
        let sounding = if self.meter_live() {
            let m = &self.meter;
            format!("Sounding now: Scan {} · Spectrum {} · Colony {}", m.scan_voices, m.spectrum_voices, m.colony_voices)
        } else {
            "Sounding now: audio not running".to_owned()
        };
        ui.label(small(sounding)).on_hover_text("Voices by the engine they were started with, as the audio thread reports them.");
        // The World engine (ADR 0009): off, or one of ten worlds heard instead of the engines.
        ui.horizontal(|ui| self.param_slider(ui, port, ParamId::World, metrics));
        ui.label(small(WORLD_NOTE)).on_hover_text(ParamId::World.desc().tooltip);

        title(ui, "Field", theme::ACCENT)
            .on_hover_text("One chemical field for the whole instrument: every note reads it and every note-on disturbs it.");
        for id in FIELD {
            match id {
                ParamId::Freeze => self.freeze_row(ui, port, metrics),
                ParamId::Seed => {
                    ui.horizontal(|ui| self.param_slider(ui, port, id, metrics));
                    ui.horizontal(|ui| {
                        ui.add_space(metrics.label + 6.0);
                        let resp = ui.button("Reseed").on_hover_text(
                            "The next seed (Seed + 1, 65535 goes to 0): the field starts again from its six new patches on the next field tick. An ordinary parameter change, so the host records and automates it.",
                        );
                        self.reseed_rect = Some(resp.rect);
                        if activated(&resp) {
                            let next = (port.param(ParamId::Seed).round() as i64 + 1).rem_euclid(65_536) as f64;
                            let _ = self.set_once(port, ParamId::Seed, next);
                        }
                        ui.label(small("Seed + 1, through the host"));
                    });
                }
                _ => {
                    ui.horizontal(|ui| self.param_slider(ui, port, id, metrics));
                }
            }
            if id == ParamId::DiffusionRatio {
                let dv = port.param(ParamId::DiffusionU) * port.param(ParamId::DiffusionRatio);
                ui.horizontal(|ui| {
                    ui.add_space(metrics.label + 6.0);
                    ui.label(RichText::new(format!("Dv = Diffusion U × V:U = {dv:.4}")).color(theme::COLD).small())
                        .on_hover_text("The diffusion of the product V that these two controls ask for.");
                });
            }
        }
        title(ui, "Motion", theme::ACCENT).on_hover_text(
            "What moves by itself, counted on the audio clock like the field: the drifts of the chemistry here, the scan path and the spectral angle in their engines. Each runs at its own fixed fraction of the Motion Rate, so together they do not repeat. Deterministic: the same seed and notes give the same performance.",
        );
        self.rows(ui, port, &MOTION, metrics);
        title(ui, "Note injection", theme::ACCENT).on_hover_text(
            "Every note-on converts some reactant to product around the key's place in the field; with a Disturbance Rate a held note does it again and again, each time a little further out. The disturbance stays after the note ends.",
        );
        self.rows(ui, port, &INJECTION, metrics);
        title(ui, "Stereo and pitch", theme::ACCENT);
        self.rows(ui, port, &SPACE, metrics);
        ui.label(small(ANCHOR_NOTE));
    }

    /// The Freeze switch: one click, one complete gesture.
    fn freeze_row(&mut self, ui: &mut egui::Ui, port: &dyn HostPort, metrics: Metrics) {
        let d = ParamId::Freeze.desc();
        let on = port.param(ParamId::Freeze) >= 0.5;
        ui.horizontal(|ui| {
            self.name_label(ui, port, ParamId::Freeze, metrics.label);
            let text = RichText::new(if on { "On" } else { "Off" }).color(if on { theme::BG } else { theme::TEXT }).strong();
            let resp = ui
                .add(egui::Button::new(text).fill(if on { theme::COLD } else { theme::RAISED }).min_size(Vec2::new(54.0, 18.0)))
                .on_hover_text(d.tooltip);
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, format!("{} switch", d.label)));
            self.rects[ParamId::Freeze.index()] = Some(resp.rect);
            if activated(&resp) {
                let _ = self.set_once(port, ParamId::Freeze, if on { 0.0 } else { 1.0 });
            }
            ui.label(small(if on { "chemistry and injection stopped" } else { "the field evolves" }));
        });
    }

    /// The readout views: what the last frame measured for each engine.
    fn readout_panel(&mut self, ui: &mut egui::Ui, port: &dyn HostPort, width: f32, height: f32) {
        ui.horizontal(|ui| {
            title(ui, "Readout", theme::ACCENT);
            for mode in Mode::ALL {
                let on = self.tab == mode;
                let resp = ui.selectable_label(on, mode.name()).on_hover_text(format!("What the last frame measured for {}", mode.name()));
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, format!("{} readout", mode.name())));
                if activated(&resp) {
                    self.tab = mode;
                }
            }
        });
        let Some(frame) = self.feed.frame() else { return };
        let (resp, painter) = ui.allocate_painter(Vec2::new(width, height), Sense::hover());
        self.readout_rect = Some(resp.rect);
        match self.tab {
            Mode::Scan => {
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Scan target waveform"));
                views::paint_scan(&painter, resp.rect, frame, views::zoom_range(views::scan_peak(frame)));
                ui.label(small(SCAN_TARGET_NOTE)).on_hover_text(
                    "The waveform the path through this frame's field gives, left and right. The voices do not jump to it: they ramp from the previous one over the following tick (a 60th of a second).",
                );
            }
            Mode::Spectrum => {
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Spectrum harmonic amplitudes"));
                let rate = self.meter_live().then_some(self.meter.sample_rate).filter(|r| *r > 0.0);
                views::paint_spectrum(&painter, resp.rect, frame, views::zoom_range(views::shell_peak(frame)), rate);
                let mask = match rate {
                    Some(rate) => format!("; rows: the harmonics a note on A3, A5, A7 keeps at {rate:.0} Hz"),
                    None => "; a note keeps the harmonics below 0.48 × the sample rate".to_owned(),
                };
                ui.label(small(format!("{SPECTRUM_NOTE}{mask}"))).on_hover_text(
                    "Harmonic n is the power of the field's spatial waves of n cycles across it, whatever their direction or place (left weights horizontal structure, right vertical, by Stereo Width). The amplitudes do not depend on the note; the note only decides how many harmonics fit below 0.48 × the sample rate, which is what the rows show.",
                );
            }
            Mode::Colony => {
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Colony tiles"));
                let inharmonicity = port.param(ParamId::ColonyInharm);
                let activity: [f64; colony::TILES] = std::array::from_fn(|i| frame.tile(i) as f64);
                let ratios = colony::ratios(&colony::stretch(inharmonicity), inharmonicity, &activity);
                views::paint_colony(&painter, resp.rect, frame, &ratios, &field_view::most_active(frame, 3));
                // The numbers of the tile under the pointer, the ratio included when the tiles are too small to hold it.
                if let Some(i) = resp.hover_pos().and_then(|p| views::tile_at(resp.rect, p)) {
                    let text = format!(
                        "region {} (column {}, row {} from the bottom)   activity {:.4}   change {:.5}   resonator × {:.3}",
                        i + 1,
                        i % colony::TILE_AXIS + 1,
                        i / colony::TILE_AXIS + 1,
                        frame.tile(i),
                        frame.tile_delta(i),
                        ratios[i]
                    );
                    resp.clone().on_hover_text_at_pointer(text);
                }
                ui.label(small(COLONY_NOTE)).on_hover_text(
                    "The field in 4 × 4 regions, laid out as in the picture of the field. a: mean saturated product in the region (green bar). Δ: how far it moved on the last tick (white bar), which is what feeds the region's resonator: its level is pulled towards a. ×: that resonator's frequency as a multiple of the note, for the Inharmonicity set now.",
                );
            }
        }
    }

    /// The engines' own controls. All of them stay on screen and keep their
    /// values; each says whether it concerns the next note.
    fn engine_panels(&mut self, ui: &mut egui::Ui, port: &dyn HostPort, metrics: Metrics, which: &[Mode]) {
        let selected = Mode::from_plain(port.param(ParamId::Mode));
        for mode in which.iter().copied() {
            ui.horizontal(|ui| {
                title(ui, &format!("{} engine", mode.name()), theme::accent(mode));
                let note = engine_only_note(mode, selected);
                ui.label(RichText::new(note).color(if mode == selected { theme::accent(mode) } else { theme::DIM }).small()).on_hover_text(
                    "These controls keep their values whichever engine is selected. They act on notes that were started with this engine, sounding ones included.",
                );
            });
            match mode {
                Mode::Scan => {
                    for id in SCAN {
                        if id == ParamId::ScanPath {
                            self.path_row(ui, port, metrics);
                        } else {
                            ui.horizontal(|ui| self.param_slider(ui, port, id, metrics));
                        }
                    }
                }
                Mode::Spectrum => self.rows(ui, port, &SPECTRUM, metrics),
                Mode::Colony => self.rows(ui, port, &COLONY, metrics),
            }
        }
    }

    /// The three scan paths.
    fn path_row(&mut self, ui: &mut egui::Ui, port: &dyn HostPort, metrics: Metrics) {
        let path = ScanPath::from_plain(port.param(ParamId::ScanPath));
        ui.horizontal(|ui| {
            self.name_label(ui, port, ParamId::ScanPath, metrics.label);
            for (p, short) in [(ScanPath::Circle, "Circle"), (ScanPath::FigureEight, "Eight"), (ScanPath::Trefoil, "Trefoil")] {
                let on = p == path;
                let button = egui::Button::new(RichText::new(short).color(if on { theme::BG } else { theme::TEXT }))
                    .fill(if on { theme::accent(Mode::Scan) } else { theme::RAISED })
                    .min_size(Vec2::new(52.0, 18.0));
                let resp = ui.add(button).on_hover_text(format!("{}. {}", p.name(), ParamId::ScanPath.desc().tooltip));
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, format!("Path {}", p.name())));
                self.path_rects[p.index()] = Some(resp.rect);
                if on {
                    self.rects[ParamId::ScanPath.index()] = Some(resp.rect);
                }
                if activated(&resp) && !on {
                    let _ = self.set_once(port, ParamId::ScanPath, p.index() as f64);
                }
            }
        });
    }

    fn rows(&mut self, ui: &mut egui::Ui, port: &dyn HostPort, ids: &[ParamId], metrics: Metrics) {
        for id in ids.iter().copied() {
            ui.horizontal(|ui| self.param_slider(ui, port, id, metrics));
        }
    }

    /// The name of a control. Double-click: back to the default.
    fn name_label(&mut self, ui: &mut egui::Ui, port: &dyn HostPort, id: ParamId, width: f32) -> egui::Response {
        let d = id.desc();
        let tip = format!(
            "{} ({} to {}; double-click the name for the default, {})",
            d.tooltip,
            d.format_plain(d.min),
            d.format_plain(d.max),
            d.format_plain(d.default)
        );
        // A control of an engine the next note does not use: its name is dimmed, the control still works.
        let selected = Mode::from_plain(port.param(ParamId::Mode));
        let idle = match d.group {
            Group::Spectrum => selected != Mode::Spectrum,
            Group::Colony => selected != Mode::Colony,
            Group::Scan => selected != Mode::Scan && !(id == ParamId::FieldBlend && selected == Mode::Spectrum),
            _ => false,
        };
        let text = RichText::new(d.label).color(if idle { theme::DIM } else { theme::TEXT });
        let name = ui
            .allocate_ui_with_layout(Vec2::new(width, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_width(width);
                ui.add(egui::Label::new(text).truncate().sense(Sense::click()))
            })
            .inner
            .on_hover_text(tip);
        if name.double_clicked() {
            let _ = self.set_once(port, id, d.default);
        }
        name
    }

    /// One slider with its name, its value field and its gesture handling.
    fn param_slider(&mut self, ui: &mut egui::Ui, port: &dyn HostPort, id: ParamId, metrics: Metrics) {
        let d = id.desc();
        let plain = port.param(id);
        let name = self.name_label(ui, port, id, metrics.label);
        ui.spacing_mut().slider_width = metrics.slider;
        // Whole-number controls slide in their own units, one step per key press.
        let (resp, value) = if d.is_stepped() {
            let mut v = plain;
            let resp = ui.add(egui::Slider::new(&mut v, d.min..=d.max).step_by(1.0).show_value(false));
            (resp, v.round())
        } else {
            let mut n = d.to_normalized(plain);
            let resp = ui.add(egui::Slider::new(&mut n, 0.0..=1.0).show_value(false));
            (resp, d.to_plain(n))
        };
        let resp = resp.on_hover_text(d.tooltip);
        resp.widget_info(|| egui::WidgetInfo::slider(true, d.to_normalized(plain), d.label));
        self.rects[id.index()] = Some(resp.rect);

        if resp.drag_started() && self.suppressed != Some(id) {
            if port.begin(id) {
                self.dragging = Some(id);
            } else {
                self.suppressed = Some(id);
                self.status = QUEUE_FULL.into();
            }
        }
        if resp.changed() && self.suppressed != Some(id) {
            if self.dragging == Some(id) {
                port.set(id, value);
            } else {
                // A click on the track or a keyboard step: a complete edit.
                let _ = self.set_once(port, id, value);
            }
        }
        if resp.drag_stopped() {
            if self.dragging == Some(id) {
                port.end(id);
                self.dragging = None;
            }
            if self.suppressed == Some(id) {
                self.suppressed = None;
            }
        }
        // The wheel over a slider moves it (one complete edit per notch) and does not scroll the page.
        if resp.hovered() && self.dragging.is_none() {
            let notches: i32 = ui.input(|i| {
                i.events
                    .iter()
                    .map(|e| match e {
                        egui::Event::MouseWheel { delta, .. } if delta.y > 0.0 => 1,
                        egui::Event::MouseWheel { delta, .. } if delta.y < 0.0 => -1,
                        _ => 0,
                    })
                    .sum()
            });
            ui.ctx().input_mut(|i| i.smooth_scroll_delta = Vec2::ZERO);
            if notches != 0 && self.suppressed != Some(id) {
                let now = port.param(id);
                let next = if d.is_stepped() {
                    now + notches as f64
                } else {
                    d.to_plain((d.to_normalized(now) + notches as f64 * WHEEL_STEP).clamp(0.0, 1.0))
                };
                if let Some(next) = d.sanitize_plain(next).filter(|v| *v != now) {
                    let _ = self.set_once(port, id, next);
                }
            }
        }

        // The value: click it to type one.
        let text = d.format_plain(port.param(id));
        if self.editing == Some(id) {
            let edit = ui
                .add(egui::TextEdit::singleline(&mut self.edit_text).desired_width(VALUE_W - 8.0).char_limit(24).hint_text(text))
                .labelled_by(name.id);
            if std::mem::take(&mut self.edit_focus) {
                edit.request_focus();
            } else if edit.lost_focus() {
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) && !self.edit_text.trim().is_empty() {
                    match d.parse_plain(&self.edit_text) {
                        Some(v) => {
                            let _ = self.set_once(port, id, v);
                        }
                        None => self.status = format!("\"{}\" is not a value for {}", self.edit_text.trim(), d.label),
                    }
                }
                self.editing = None;
            }
        } else {
            let field = ui
                .add(egui::Label::new(RichText::new(&text).color(theme::COLD).monospace()).sense(Sense::click()))
                .on_hover_text("Click to type a value, then press Enter");
            field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{} value {text}", d.label)));
            if activated(&field) {
                self.editing = Some(id);
                self.edit_text.clear();
                self.edit_focus = true;
            }
        }
    }

    /// The scope, the meters and the counters: real output, or a plain statement that there is none.
    fn output_panel(&mut self, ui: &mut egui::Ui, port: &dyn HostPort, telemetry: bool) {
        title(ui, "Scope and meters", theme::ACCENT);
        if !telemetry {
            ui.label(RichText::new("Meters unavailable in this host").color(theme::DIM));
            return;
        }
        if !self.meter_live() {
            ui.label(RichText::new("Meters: audio not running").color(theme::DIM));
            ui.label(RichText::new("Scope: audio not running").color(theme::DIM));
            return;
        }
        ui.horizontal_top(|ui| {
            if port.telemetry().is_some() {
                ui.vertical(|ui| {
                    let range = views::scope_range(&self.scope);
                    let width = (ui.available_width() * 0.45).clamp(150.0, 320.0);
                    let (resp, painter) = ui.allocate_painter(Vec2::new(width, 52.0), Sense::hover());
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Output scope"));
                    self.scope_rect = Some(resp.rect);
                    views::paint_scope(&painter, resp.rect, &self.scope, range);
                    ui.label(small(format!("Scope: the output, newest {} frames, ±{} of full scale", self.scope.len(), views::range_text(range))));
                });
            } else {
                ui.label(RichText::new("Scope unavailable in this host").color(theme::DIM));
            }
            ui.vertical(|ui| {
                ui.horizontal_wrapped(|ui| {
                    for (name, value, colour) in [("L", self.hold_l, theme::LEFT), ("R", self.hold_r, theme::RIGHT)] {
                        let (rect, _) = ui.allocate_exact_size(Vec2::new(56.0, 10.0), Sense::hover());
                        ui.painter().rect_filled(rect, 2.0, theme::RAISED);
                        let mut fill = rect;
                        fill.set_width(rect.width() * views::bar_fraction(value));
                        ui.painter().rect_filled(fill, 2.0, colour);
                        ui.label(RichText::new(format!("{name} {:5.1} dB", views::db(value))).monospace().small());
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    let shaping = self.hold_pre > CEILING_KNEE;
                    let text = if shaping { format!("Ceiling active ({:+.1} dB in)", views::db(self.hold_pre)) } else { "Ceiling idle".to_owned() };
                    ui.label(RichText::new(text).color(if shaping { theme::WARN } else { theme::DIM }).small()).on_hover_text(
                        "Output above 0.85 of full scale is rounded off so it never passes 0.99. Lower Output if this is active most of the time.",
                    );
                    let m = self.meter;
                    piece(ui, format!("Pre-ceiling peak {:.1} dB", views::db(self.hold_pre))).on_hover_text("The level before the ceiling, both channels.");
                    counter(ui, "Protection", m.protection as u64, theme::WARN, "Output frames so far whose level was above the ceiling's knee.");
                    piece(ui, format!("Voices {}/{MAX_VOICES}", m.voices));
                    piece(ui, format!("Fades {}/{RESIDUALS}", m.residuals)).on_hover_text("Short fades of voices that were cut to make room.");
                });
                ui.horizontal_wrapped(|ui| {
                    let m = self.meter;
                    piece(ui, "Faults:");
                    counter(ui, "solver", m.solver_faults as u64, theme::HOT, "Solver steps refused. Stays 0 with admitted settings; if not, please report it.");
                    counter(ui, "readout", m.readout_faults as u64, theme::HOT, "Readouts refused because they were not finite. Stays 0.");
                    counter(ui, "voice", m.voice_faults as u64, theme::HOT, "Voices ended because their output was not finite. Stays 0.");
                    counter(ui, "output", m.output_faults as u64, theme::HOT, "Output frames replaced by silence because they were not finite. Stays 0.");
                    counter(ui, "Edits rejected", port.rejected_edits(), theme::WARN, "Editor edits the plugin could not take because its edit queue was full.");
                    counter(ui, "Notes injected", m.injections as u64, theme::DIM, "Note-ons that disturbed the field so far.");
                });
            });
        });
    }

    fn status_line(&mut self, ui: &mut egui::Ui, port: &dyn HostPort, telemetry: bool) {
        let mut notes: Vec<String> = Vec::new();
        if telemetry && self.meter_seen {
            let m = &self.meter;
            if m.rejected_calls > 0 {
                notes.push(format!("{} block(s) with malformed or too many events were refused and silenced", m.rejected_calls));
            }
            if m.ledger_overflows > 0 {
                notes.push(format!("{} note overflow(s): more than 4096 keys were held", m.ledger_overflows));
            }
            if m.malformed_events > 0 {
                notes.push(format!("{} malformed event(s) ignored", m.malformed_events));
            }
            if m.note_ends_dropped > 0 {
                notes.push(format!("{} note end(s) were not collected by the host and were dropped", m.note_ends_dropped));
            }
            if m.flush_ignored > 0 {
                notes.push(format!("{} note or pedal event(s) arrived outside a processing block and were ignored", m.flush_ignored));
            }
            if m.steals > 0 {
                notes.push(format!("{} voice(s) stolen ({MAX_VOICES} voices)", m.steals));
            }
            if m.residual_evictions > 0 {
                notes.push(format!("{} fade(s) cut short", m.residual_evictions));
            }
        }
        let rejected = port.rejected_edits();
        if rejected > 0 {
            notes.push(format!("{rejected} edit(s) rejected: the edit queue was full"));
        }
        let refused = port.refused_reports();
        if refused > 0 {
            notes.push(format!("{refused} gesture report(s) dropped: the host kept refusing them (the edits were applied)"));
        }
        let message = !self.status.is_empty() && !self.status_in_header;
        if message || !notes.is_empty() {
            ui.separator();
        }
        if message {
            ui.colored_label(theme::WARN, &self.status);
        }
        if !notes.is_empty() {
            ui.label(RichText::new(notes.join("   ·   ")).color(theme::DIM).small());
        }
    }

    fn refresh_listing(&mut self) {
        self.listing = self.preset_dir.as_deref().map(library::list).unwrap_or_default();
    }

    fn library(&mut self, ui: &mut egui::Ui, port: &dyn HostPort) {
        title(ui, "Preset files", theme::ACCENT);
        match &self.preset_dir {
            Some(d) => ui.label(small(format!("Folder: {}", d.display()))),
            None => ui.label(RichText::new("No preset folder is available on this system").color(theme::WARN)),
        };
        ui.label(small(RECIPE_NOTE));
        ui.horizontal(|ui| {
            let label = ui.label("Save as");
            let edit = ui
                .add(
                    egui::TextEdit::singleline(&mut self.save_name)
                        .char_limit(MAX_NAME_BYTES / 4)
                        .desired_width(160.0)
                        .hint_text("preset name"),
                )
                .labelled_by(label.id);
            if edit.changed() {
                self.confirm_overwrite = false;
            }
            let label = if self.confirm_overwrite { "Overwrite" } else { "Save" };
            if activated(&ui.button(label)) {
                self.save(port);
            }
        });
        ui.horizontal(|ui| {
            let label = ui.label("Load file");
            ui.add(egui::TextEdit::singleline(&mut self.import_path).desired_width(300.0).hint_text("path to a .morphogenesispreset file"))
                .labelled_by(label.id);
            if activated(&ui.button("Load")) {
                let path = PathBuf::from(self.import_path.trim());
                self.import(&path, port);
            }
        });
        let listing = self.listing.clone();
        if listing.is_empty() {
            ui.label(RichText::new("No saved presets yet").color(theme::DIM));
        }
        ui.horizontal_wrapped(|ui| {
            for (name, path) in listing {
                if activated(&ui.button(format!("Load {name}"))) {
                    self.import(&path, port);
                }
            }
        });
    }

    fn save(&mut self, port: &dyn HostPort) {
        let Some(dir) = self.preset_dir.clone() else {
            self.status = LibraryError::NoDirectory.to_string();
            return;
        };
        let preset = Preset { name: self.save_name.trim().to_owned(), description: String::new(), params: snapshot_values(port) };
        if mor_core::state::validate_name(&preset.name).is_err() {
            self.status = LibraryError::BadName.to_string();
            return;
        }
        match library::save(&dir, &preset, self.confirm_overwrite) {
            Ok(path) => {
                self.status = format!("Saved {}", path.display());
                self.confirm_overwrite = false;
                self.refresh_listing();
            }
            Err(LibraryError::Exists(path)) => {
                self.status = format!("{} already exists. Press Overwrite to replace it.", path.display());
                self.confirm_overwrite = true;
            }
            Err(e) => self.status = e.to_string(),
        }
    }

    /// Loads a preset file. On any error the current patch is untouched.
    fn import(&mut self, path: &std::path::Path, port: &dyn HostPort) {
        match library::load(path) {
            Ok(preset) => self.apply_patch(port, &preset.params, format!("Loaded {}", preset.name)),
            Err(e) => self.status = format!("{}: {e}", path.display()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_parameter_has_exactly_one_place_and_it_is_its_groups() {
        let mut placed: Vec<ParamId> = vec![ParamId::Mode, ParamId::World];
        for list in [&FIELD[..], &MOTION[..], &INJECTION[..], &SCAN[..], &SPECTRUM[..], &COLONY[..], &SPACE[..], &STRIP[..]] {
            placed.extend_from_slice(list);
        }
        let mut sorted = placed.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted, ParamId::ALL.to_vec(), "all 41 parameters, each once");
        assert_eq!(placed.len(), PARAM_COUNT);
        let in_group = |ids: &[ParamId], groups: &[Group]| ids.iter().all(|id| groups.contains(&id.desc().group));
        assert!(in_group(&FIELD, &[Group::Field]));
        assert!(in_group(&MOTION, &[Group::Motion]));
        assert!(in_group(&INJECTION, &[Group::Injection]));
        assert!(in_group(&SCAN, &[Group::Scan]));
        assert!(in_group(&SPECTRUM, &[Group::Spectrum]));
        assert!(in_group(&COLONY, &[Group::Colony]));
        assert!(in_group(&SPACE, &[Group::Output]));
        assert!(in_group(&STRIP, &[Group::Envelope, Group::Output]));
        assert_eq!(ParamId::Mode.desc().group, Group::Engine);
        assert_eq!(ParamId::World.desc().group, Group::World);
        // Everything but the three switches is a slider with a value field.
        assert_eq!(sliders().len(), PARAM_COUNT - 3);
        assert_eq!(engine_only_note(Mode::Colony, Mode::Scan), "affects Colony notes only");
        assert_eq!(engine_only_note(Mode::Scan, Mode::Scan), "the next note plays Scan");
    }

    /// The arrows always go to the neighbour of the preset loaded or
    /// recognised last, for a list of any length.
    #[test]
    fn the_arrows_go_to_the_neighbour_in_a_list_of_any_length() {
        assert_eq!(neighbour(0, None, true), None);
        assert_eq!(neighbour(0, Some(3), false), None);
        assert_eq!((neighbour(1, Some(0), true), neighbour(1, Some(0), false)), (Some(0), Some(0)));
        for count in [2usize, 3, 18, 19] {
            for i in 0..count {
                assert_eq!(neighbour(count, Some(i), true), Some((i + 1) % count));
                assert_eq!(neighbour(count, Some(i), false), Some((i + count - 1) % count));
            }
            // With no preset to start from: the ends of the list.
            assert_eq!((neighbour(count, None, true), neighbour(count, None, false)), (Some(0), Some(count - 1)));
            // A stale index (the list got shorter) is no preset to start from.
            assert_eq!(neighbour(count, Some(count + 4), true), Some(0));
        }
    }
}
