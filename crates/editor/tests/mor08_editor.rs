//! MOR-08: the shared editor, driven through real pointer, wheel, text and
//! keyboard input against a recording control port.
//!
//! The function under test is the one the embedded window runs every frame
//! (`EditorUi::draw`). Everything shown as live in these tests comes from a
//! real engine that processes audio and publishes through the real telemetry
//! rings, never from invented numbers (the one exception, counters that an
//! admitted performance cannot raise, says so where it is used). Embedding
//! in a native window is tested in the adapter crates.

use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use mor_core::engine::{preview_frame, Engine, Meter, PrepareSpec};
use mor_core::field::injection::key_position;
use mor_core::field::seed::patches;
use mor_core::field::{CELLS, N};
use mor_core::midi::{EventBuffer, EventKind, NoteAddr, Origin};
use mor_core::params::{Mode, ParamId as P, ParamValues, ScanPath, Unit, DESCRIPTORS, PARAM_COUNT};
use mor_core::presets::{menu, FACTORY, MENU_COUNT};
use mor_core::readout::q_of;
use mor_core::readout::scan::STEREO_OFFSET;
use mor_core::readout::telemetry::{at, flags, FieldFrame};
use mor_core::rt::{Telemetry, FRAME_RING};
use mor_core::state::Preset;
use mor_editor::field_view::{
    self, palette, palette_position, pixel_index, Layer, Source, LABEL_AFTER_GAP, LABEL_EVOLVING, LABEL_FAULT, LABEL_FROZEN, LABEL_HELD,
    LABEL_LOW_CONTRAST, LABEL_PREVIEW, LABEL_STOPPED, LABEL_WORLD, MARK_FADE_TICKS, STALE_FRAMES, WALL,
};
use mor_editor::port::well_formed;
use mor_editor::ui::{
    engine_only_note, matching_factory, same_patch, sliders, ANCHOR_NOTE, COLONY_NOTE, NEXT_NOTE, SCAN_TARGET_NOTE, SNAPSHOT_NOTE,
    SPECTRUM_NOTE, WORLD_NOTE,
};
use mor_editor::{EditorUi, HostPort, LoopbackPort, PortEvent, INITIAL_SIZE, MAX_SIZE, MIN_SIZE};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;

struct Fixture {
    ui: EditorUi,
    port: Arc<LoopbackPort>,
}

impl Fixture {
    fn new(with_meter: bool) -> Fixture {
        Fixture::with_values(&ParamValues::default(), with_meter)
    }

    fn with_values(values: &ParamValues, with_meter: bool) -> Fixture {
        let mut ui = EditorUi::new();
        ui.preset_dir = None;
        Fixture { ui, port: Arc::new(LoopbackPort::new(values, with_meter)) }
    }
}

fn harness_with(fx: Fixture, w: f32, h: f32, ppp: f32) -> Harness<'static, Fixture> {
    // 50 ms per frame, so two clicks a few frames apart are a double click.
    let mut h = Harness::builder()
        .with_size(egui::vec2(w, h))
        .with_pixels_per_point(ppp)
        .with_step_dt(0.05)
        .build_ui_state(|ui, fx: &mut Fixture| fx.ui.draw(ui, fx.port.as_ref()), fx);
    h.run();
    h
}

/// The initial size of the editor.
fn harness(fx: Fixture) -> Harness<'static, Fixture> {
    harness_with(fx, INITIAL_SIZE.0 as f32, INITIAL_SIZE.1 as f32, 1.0)
}

/// Tall enough that the preset file section needs no scrolling.
fn tall(fx: Fixture) -> Harness<'static, Fixture> {
    harness_with(fx, 1100.0, 1200.0, 1.0)
}

fn value(h: &Harness<'_, Fixture>, id: P) -> f64 {
    h.state().port.param(id)
}

fn values(h: &Harness<'_, Fixture>) -> ParamValues {
    h.state().port.params.snapshot()
}

fn sets(events: &[PortEvent]) -> Vec<P> {
    let mut ids: Vec<P> = Vec::new();
    for e in events {
        if let PortEvent::Set(id, _) = e {
            if !ids.contains(id) {
                ids.push(*id);
            }
        }
    }
    ids
}

fn begins(events: &[PortEvent]) -> usize {
    events.iter().filter(|e| matches!(e, PortEvent::Begin(_))).count()
}

/// The three calls of one complete edit.
fn gesture(id: P, plain: f64) -> Vec<PortEvent> {
    vec![PortEvent::Begin(id), PortEvent::Set(id, plain), PortEvent::End(id)]
}

fn press(h: &mut Harness<'_, Fixture>, at: egui::Pos2) {
    h.hover_at(at);
    h.run();
    h.drag_at(at);
    h.run();
}

fn move_to(h: &mut Harness<'_, Fixture>, from: egui::Pos2, to: egui::Pos2) {
    for k in 1..=6 {
        h.hover_at(from + (to - from) * (k as f32 / 6.0));
        h.run();
    }
}

fn button_event(at: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }
}

fn release(h: &mut Harness<'_, Fixture>, at: egui::Pos2) {
    h.event(button_event(at, false));
    h.run();
    h.remove_cursor();
    h.run();
}

/// Presses, moves and releases the primary button, running frames between.
fn drag(h: &mut Harness<'_, Fixture>, from: egui::Pos2, to: egui::Pos2) {
    press(h, from);
    move_to(h, from, to);
    release(h, to);
}

fn slider_points(h: &Harness<'_, Fixture>, label: &str, a: f32, b: f32) -> (egui::Pos2, egui::Pos2) {
    let rect = h.get_by_role_and_label(Role::Slider, label).rect();
    (egui::pos2(rect.left() + rect.width() * a, rect.center().y), egui::pos2(rect.left() + rect.width() * b, rect.center().y))
}

fn wheel(h: &mut Harness<'_, Fixture>, at: egui::Pos2, up: bool) {
    h.hover_at(at);
    h.run();
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, if up { 1.0 } else { -1.0 }),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
        source: egui::MouseWheelSource::Wheel,
    });
    h.run_steps(6);
    h.remove_cursor();
    h.run();
}

fn double_click(h: &mut Harness<'_, Fixture>, at: egui::Pos2) {
    h.hover_at(at);
    h.step();
    for _ in 0..2 {
        // Single frames (50 ms each): the two clicks are 100 ms apart.
        h.drag_at(at);
        h.step();
        h.event(button_event(at, false));
        h.step();
    }
    h.remove_cursor();
    h.run();
}

/// Where the value field of the control called `label` is. ("Decay value"
/// is also the end of "Resonance Decay value": the name has to start it.)
fn value_field_rect(h: &Harness<'_, Fixture>, label: &str) -> egui::Rect {
    let prefix = format!("{label} value ");
    h.get_by(|n| n.label().is_some_and(|l| l.starts_with(&prefix))).rect()
}

fn click_at(h: &mut Harness<'_, Fixture>, at: egui::Pos2) {
    h.hover_at(at);
    h.run();
    h.event(button_event(at, true));
    h.event(button_event(at, false));
    h.run();
    h.remove_cursor();
    h.run();
}

/// Types `text` into the value field of the control called `label` and presses Enter.
fn type_value(h: &mut Harness<'_, Fixture>, label: &str, text: &str) {
    let at = value_field_rect(h, label).center();
    click_at(h, at);
    h.run_steps(3);
    let field = h.get_by_role_and_label(Role::TextInput, label);
    assert!(field.is_focused(), "{label}: the value field takes the keyboard when it opens");
    field.type_text(text);
    h.run();
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

fn choose_preset(h: &mut Harness<'_, Fixture>, name: &str) {
    for _ in 0..3 {
        if h.query_by_label(name).is_some() {
            break;
        }
        h.get_by_role(Role::ComboBox).click();
        h.run();
    }
    // The list is longer than its window: bring the entry into view first.
    h.get_by_label(name).scroll_to_me();
    h.run_steps(10);
    h.get_by_label(name).click();
    h.run();
}

fn has_text(h: &Harness<'_, Fixture>, needle: &str) -> bool {
    h.query_all_by_label_contains(needle).next().is_some()
}

fn has_label(h: &Harness<'_, Fixture>, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

/// A real engine playing, published the way an adapter publishes it.
struct Rig {
    engine: Engine,
    events: EventBuffer,
    l: Vec<f32>,
    r: Vec<f32>,
}

const BLOCK: usize = 256;

impl Rig {
    fn new(patch: &ParamValues, rate: f64) -> Rig {
        Rig {
            engine: Engine::new(PrepareSpec { sample_rate: rate, max_block: BLOCK }, patch).unwrap(),
            events: EventBuffer::new(),
            l: vec![0.0; BLOCK],
            r: vec![0.0; BLOCK],
        }
    }

    fn note_on(&mut self, key: u8, velocity: f32) {
        self.events.push(0, EventKind::NoteOn { origin: Origin::Midi, channel: 0, key, note_id: -1, velocity });
    }

    fn note_off(&mut self, key: u8) {
        self.events.push(0, EventKind::NoteOff { origin: Origin::Midi, addr: NoteAddr::key(0, key) });
    }

    /// Host automation, at the start of the next block.
    fn param(&mut self, id: P, plain: f64) {
        self.events.push(0, EventKind::Param { id, plain });
    }

    /// One block: process, publish the telemetry and the meter. Returns the meter.
    fn block(&mut self, port: &LoopbackPort) -> Meter {
        self.engine.process(&self.events, &mut self.l, &mut self.r);
        self.events.clear();
        // The scope staging is exactly what went to the host's buffers.
        assert!(self.engine.scope().iter().zip(self.l.iter().zip(self.r.iter())).all(|(s, (l, r))| s[0] == *l && s[1] == *r));
        port.telemetry.as_ref().unwrap().publish(&mut self.engine);
        let m = self.engine.take_meter();
        port.meter.as_ref().unwrap().publish(&m);
        m
    }

    /// `blocks` blocks, with one editor frame after each.
    fn run(&mut self, h: &mut Harness<'_, Fixture>, blocks: usize) -> Meter {
        let port = h.state().port.clone();
        let mut m = Meter::default();
        for _ in 0..blocks {
            m = self.block(&port);
            h.run_steps(1);
        }
        m
    }

    /// Blocks, with an editor frame after each, until the editor has taken
    /// a new field frame: the frame on screen is then the engine's field as
    /// it is now.
    fn run_to_frame(&mut self, h: &mut Harness<'_, Fixture>) {
        let received = h.state().ui.frames_received();
        for _ in 0..40 {
            self.run(h, 1);
            if h.state().ui.frames_received() > received {
                return;
            }
        }
        panic!("the engine published no frame in 40 blocks");
    }

    /// What the engine's field is right now, as a frame.
    fn frame(&self) -> FieldFrame {
        let mut f = FieldFrame::new();
        self.engine.capture_frame(&mut f);
        f
    }
}

/// The frame on screen without the transport's own mark.
fn words_without_gap_mark(frame: &FieldFrame) -> Vec<u32> {
    let mut w = frame.words().to_vec();
    w[at::FLAGS] &= !flags::AFTER_GAP;
    w
}

/// Every pixel of the picture is the palette colour of that cell's value in
/// `frame`, and reads back to that value within half a palette step.
fn assert_picture_is(ui: &EditorUi, frame: &FieldFrame, layer: Layer) {
    assert_eq!(ui.field_layer(), layer);
    let pixels = ui.field_pixels();
    assert_eq!(pixels.len(), N * N);
    let (lo, hi) = layer.range();
    for y in 0..N {
        for x in 0..N {
            let (u, v) = (frame.u(x, y), frame.v(x, y));
            let want = match layer {
                Layer::U => u,
                Layer::V | Layer::Medium => v,
                Layer::Blend => q_of(u as f64, v as f64, frame.f(at::BLEND) as f64) as f32,
            };
            let pixel = pixels[pixel_index(x, y)];
            let t = ((want - lo) / (hi - lo)).clamp(0.0, 1.0);
            assert_eq!(pixel, palette(t), "cell ({x}, {y}) of {layer:?}");
            let read = lo + palette_position(pixel).expect("a palette colour") * (hi - lo);
            assert!((read - want.clamp(lo, hi)).abs() <= 0.51 * (hi - lo) / 255.0, "cell ({x}, {y}): colour says {read}, the field {want}");
        }
    }
}

/// Where cell coordinate `(cx, cy)` is on screen, written out independently
/// of the editor: cells are squares of `side/64`, a cell's value sits in the
/// middle of its square, `y` grows upwards, everything wraps.
fn screen(rect: egui::Rect, cx: f64, cy: f64) -> egui::Pos2 {
    let cell = rect.width() as f64 / 64.0;
    egui::pos2(
        (rect.left() as f64 + (cx + 0.5).rem_euclid(64.0) * cell) as f32,
        (rect.bottom() as f64 - (cy + 0.5).rem_euclid(64.0) * cell) as f32,
    )
}

fn close(a: egui::Pos2, b: egui::Pos2) -> bool {
    (a - b).length() < 0.02
}

#[test]
fn one_screen_shows_every_control_and_drawing_sends_nothing() {
    let h = harness(Fixture::new(true));
    for id in sliders() {
        h.get_by_role_and_label(Role::Slider, id.desc().label);
        value_field_rect(&h, id.desc().label);
    }
    for name in [
        "Engine Scan",
        "Engine Spectrum",
        "Engine Colony",
        "Path Circle",
        "Path Figure Eight",
        "Path Trefoil Trace",
        "Freeze Field switch",
        "Reseed",
        "<",
        ">",
        "Save / Load",
        "Panic",
        "Field layer U",
        "Field layer V",
        "Field layer Blend q",
        "Scan readout",
        "Spectrum readout",
        "Colony readout",
    ] {
        h.get_by_label(name);
    }
    let preset = matching_factory(&ParamValues::default()).map_or("Custom patch", |i| FACTORY[i].name);
    h.get_by_role_and_label(Role::ComboBox, &format!("Preset: {preset}"));
    for picture in ["Field picture", "Scan target waveform"] {
        h.get_by_role_and_label(Role::Image, picture);
    }
    // Every one of the 40 parameters has a control, and a name that explains it.
    assert_eq!(sliders().len() + 3, DESCRIPTORS.len(), "no parameter is left without a place");
    let ui = &h.state().ui;
    for d in DESCRIPTORS.iter() {
        assert!(ui.control_rect(d.id).is_some(), "{} has no control on screen", d.key);
        h.get_by_role_and_label(Role::Label, d.label);
    }
    assert!(Mode::ALL.iter().all(|m| ui.mode_button_rect(*m).is_some()) && ScanPath::ALL.iter().all(|p| ui.path_button_rect(*p).is_some()));
    assert_eq!(ui.control_rect(P::Mode), ui.mode_button_rect(Mode::Scan), "the default patch plays Scan");
    assert_eq!(ui.control_rect(P::ScanPath), ui.path_button_rect(ScanPath::Circle));
    // The engine selector says what it does, and the current choice is in the header.
    assert!(has_label(&h, NEXT_NOTE));
    assert!(has_label(&h, "Next note: Scan"));
    // The engines' own panels are all there, each saying whom it concerns.
    for mode in Mode::ALL {
        assert!(has_label(&h, &format!("{} engine", mode.name())));
        assert!(has_label(&h, &engine_only_note(mode, Mode::Scan)));
    }
    assert!(
        has_label(&h, "affects Spectrum notes only")
            && has_label(&h, "affects Colony notes only")
            && has_label(&h, "the next note plays Scan")
    );
    // What the anchor does at its ends, the resulting Dv, and what the picture is.
    assert!(has_label(&h, ANCHOR_NOTE));
    assert!(has_label(&h, "Dv = Diffusion U × V:U = 0.0800"));
    assert!(has_label(&h, SNAPSHOT_NOTE) && has_label(&h, SCAN_TARGET_NOTE));
    // Nothing was sent to the host by drawing.
    assert!(h.state().port.take_events().is_empty());
    assert_eq!(h.state().port.panics.load(Ordering::Acquire), 0);
}

/// The rectangles of everything that takes input, by name.
fn control_rects(h: &Harness<'_, Fixture>) -> Vec<(String, egui::Rect)> {
    let ui = &h.state().ui;
    let mut rects: Vec<(String, egui::Rect)> = Vec::new();
    for id in sliders() {
        rects.push((id.desc().label.to_owned(), h.get_by_role_and_label(Role::Slider, id.desc().label).rect()));
        rects.push((format!("{} value", id.desc().label), value_field_rect(h, id.desc().label)));
    }
    for d in DESCRIPTORS.iter() {
        rects.push((format!("{} name", d.label), h.get_by_role_and_label(Role::Label, d.label).rect()));
    }
    for m in Mode::ALL {
        rects.push((format!("Engine {}", m.name()), ui.mode_button_rect(m).unwrap()));
    }
    for p in ScanPath::ALL {
        rects.push((format!("Path {}", p.name()), ui.path_button_rect(p).unwrap()));
    }
    for name in [
        "<",
        ">",
        "Save / Load",
        "Panic",
        "Reseed",
        "Freeze Field switch",
        "Field layer U",
        "Field layer V",
        "Field layer Blend q",
        "Scan readout",
        "Spectrum readout",
        "Colony readout",
    ] {
        rects.push((name.to_owned(), h.get_by_label(name).rect()));
    }
    rects.push(("preset".to_owned(), h.get_by_role(Role::ComboBox).rect()));
    rects.push(("field".to_owned(), ui.field_rect().unwrap()));
    rects.push(("readout".to_owned(), ui.readout_rect().unwrap()));
    if let Some(scope) = ui.scope_rect() {
        rects.push(("scope".to_owned(), scope));
    }
    rects
}

fn assert_no_overlap(rects: &[(String, egui::Rect)], what: &str) {
    for (name, r) in rects {
        assert!(r.width() >= 8.0 && r.height() >= 8.0, "{what}: {name} collapsed: {r:?}");
    }
    for (i, (a_name, a)) in rects.iter().enumerate() {
        for (b_name, b) in rects.iter().skip(i + 1) {
            assert!(!a.shrink(0.5).intersects(b.shrink(0.5)), "{what}: {a_name} {a:?} overlaps {b_name} {b:?}");
        }
    }
}

#[test]
fn at_the_initial_size_nothing_is_clipped_or_overlapping_at_any_scale() {
    for ppp in [1.0, 1.5, 2.0] {
        for mode in Mode::ALL {
            let patch = ParamValues::default().with(P::Mode, mode.index() as f64);
            let mut h = harness_with(Fixture::with_values(&patch, true), INITIAL_SIZE.0 as f32, INITIAL_SIZE.1 as f32, ppp);
            // With audio running, so that the scope and the meters take their room too.
            let mut rig = Rig::new(&patch, 48_000.0);
            rig.note_on(57, 1.0);
            rig.run(&mut h, 12);
            assert!(h.state().ui.scope_rect().is_some(), "the scope is on screen");
            assert_eq!(h.state().ui.readout_tab(), mode);
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(INITIAL_SIZE.0 as f32, INITIAL_SIZE.1 as f32)).shrink(4.0);
            let rects = control_rects(&h);
            for (name, r) in &rects {
                assert!(screen.contains_rect(*r), "scale {ppp}, {mode:?}: {name} is clipped: {r:?}");
            }
            assert_no_overlap(&rects, &format!("scale {ppp}, {mode:?}"));
            // Large enough to hit: sliders and buttons.
            for id in sliders() {
                let r = h.get_by_role_and_label(Role::Slider, id.desc().label).rect();
                assert!(r.width() >= 80.0 && r.height() >= 14.0, "scale {ppp}: {} slider {r:?}", id.desc().label);
            }
            for m in Mode::ALL {
                let r = h.state().ui.mode_button_rect(m).unwrap();
                assert!(r.width() >= 50.0 && r.height() >= 22.0, "{r:?}");
            }
            // The pictures have real room; the field is a square.
            let field = h.state().ui.field_rect().unwrap();
            assert!(field.width() >= 380.0 && field.width() == field.height(), "field {field:?}");
            let readout = h.state().ui.readout_rect().unwrap();
            assert!(readout.width() >= 280.0 && readout.height() >= 96.0, "readout {readout:?}");
            // The field's status line is on screen, whole.
            for text in [LABEL_EVOLVING, SNAPSHOT_NOTE] {
                assert!(screen.contains_rect(h.get_by_label(text).rect()), "scale {ppp}: {text}");
            }
        }
    }
}

#[test]
fn the_minimum_size_and_high_dpi_keep_every_control_reachable() {
    for (w, hgt, ppp) in [
        (MIN_SIZE.0 as f32, MIN_SIZE.1 as f32, 1.0),
        (MIN_SIZE.0 as f32, MIN_SIZE.1 as f32, 2.0),
        (MAX_SIZE.0 as f32, MAX_SIZE.1 as f32, 1.0),
    ] {
        let mut h = harness_with(Fixture::new(true), w, hgt, ppp);
        let mut rig = Rig::new(&ParamValues::default(), 48_000.0);
        rig.note_on(57, 1.0);
        rig.run(&mut h, 12);
        assert_no_overlap(&control_rects(&h), &format!("{w}x{hgt}@{ppp}"));
        // The field and the shared controls need no scrolling even at the minimum size.
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, hgt));
        let field = h.state().ui.field_rect().unwrap();
        assert!(screen.contains_rect(field) && field.width() >= 300.0 && field.width() == field.height(), "{w}x{hgt}: {field:?}");
        for id in [P::Feed, P::Kill, P::Evolution, P::Seed] {
            assert!(screen.contains_rect(h.get_by_role_and_label(Role::Slider, id.desc().label).rect()), "{w}x{hgt}: {id:?}");
        }
        assert!(screen.contains_rect(h.state().ui.mode_button_rect(Mode::Colony).unwrap()));
        // Every slider, wherever the layout put it, can be scrolled into view and used.
        for id in sliders() {
            let d = id.desc();
            h.get_by_role_and_label(Role::Slider, d.label).scroll_to_me();
            h.run_steps(12); // the scroll animates over a few frames
            let rect = h.get_by_role_and_label(Role::Slider, d.label).rect();
            assert!(screen.contains_rect(rect), "{w}x{hgt}@{ppp}: {} cannot be reached: {rect:?}", d.label);
            h.state().port.host_sets(id, d.min);
            h.run();
            let (from, to) = slider_points(&h, d.label, 0.1, 0.9);
            h.state().port.take_events();
            drag(&mut h, from, to);
            let events = h.state().port.take_events();
            assert!(well_formed(&events) && begins(&events) == 1 && sets(&events) == vec![id], "{w}x{hgt}@{ppp} {}: {events:?}", d.label);
            assert!(
                d.to_normalized(value(&h, id)) > 0.6,
                "{w}x{hgt}@{ppp}: the scrolled-to {} did not respond: {}",
                d.label,
                value(&h, id)
            );
        }
        // And so can the output section at the very bottom.
        rig.run(&mut h, 4);
        h.get_by_role_and_label(Role::Image, "Output scope").scroll_to_me();
        h.run_steps(12);
        rig.run(&mut h, 2);
        assert!(screen.contains_rect(h.state().ui.scope_rect().unwrap()), "{w}x{hgt}@{ppp}: the scope cannot be reached");
    }
}

#[test]
fn dragging_a_slider_is_exactly_one_gesture() {
    let mut h = harness(Fixture::new(true));
    let before = value(&h, P::Width);
    let (from, to) = slider_points(&h, "Stereo Width", 0.3, 0.9);
    drag(&mut h, from, to);
    let events = h.state().port.take_events();
    assert!(well_formed(&events), "{events:?}");
    assert_eq!(events.first(), Some(&PortEvent::Begin(P::Width)));
    assert_eq!(events.last(), Some(&PortEvent::End(P::Width)));
    assert_eq!(begins(&events), 1, "one gesture for the whole drag");
    assert!(events.iter().filter(|e| matches!(e, PortEvent::Set(..))).count() >= 3);
    assert_eq!(sets(&events), vec![P::Width], "no other parameter was touched");
    let after = value(&h, P::Width);
    assert!(after > before + 0.3 && after <= 1.0, "{before} -> {after}");
    assert!(h.state().ui.dragging().is_none());
    // The value text follows.
    assert!(has_text(&h, &format!("Stereo Width value {}", P::Width.desc().format_plain(after))));
}

#[test]
fn every_slider_takes_drag_wheel_keys_text_and_reset_as_whole_gestures() {
    let mut h = harness(Fixture::new(true));
    for id in sliders() {
        let d = id.desc();
        let check = |h: &Harness<'_, Fixture>, what: &str, gestures: usize| {
            let events = h.state().port.take_events();
            assert!(well_formed(&events), "{} {what}: {events:?}", d.key);
            assert_eq!(begins(&events), gestures, "{} {what}: {events:?}", d.key);
            assert!(sets(&events).iter().all(|s| *s == id), "{} {what}: another parameter was touched", d.key);
            let v = value(h, id);
            assert!(d.is_valid_plain(v), "{} {what}: {v} is not a valid value", d.key);
            for e in &events {
                if let PortEvent::Set(_, v) = e {
                    assert!(d.is_valid_plain(*v), "{} {what}: sent {v}", d.key);
                }
            }
            v
        };
        // Drag to the left part, then to the right part.
        let (from, to) = slider_points(&h, d.label, 0.5, 0.2);
        drag(&mut h, from, to);
        let low = check(&h, "drag down", 1);
        let (from, to) = slider_points(&h, d.label, 0.2, 0.7);
        drag(&mut h, from, to);
        let high = check(&h, "drag up", 1);
        assert!(high > low, "{}: {low} -> {high}", d.key);
        // The wheel: one notch, one complete edit, and the page does not scroll.
        let at = h.get_by_role_and_label(Role::Slider, d.label).rect().center();
        wheel(&mut h, at, true);
        let up = check(&h, "wheel up", 1);
        assert!(up > high, "{}: wheel up {high} -> {up}", d.key);
        if d.is_stepped() {
            assert_eq!(up, high + 1.0, "{}: one notch is one step", d.key);
        }
        wheel(&mut h, at, false);
        let down = check(&h, "wheel down", 1);
        assert!(down < up);
        assert_eq!(h.get_by_role_and_label(Role::Slider, d.label).rect().center(), at, "{}: the wheel did not scroll the page", d.key);
        // Keyboard: focus the slider and step it with the arrow keys.
        h.get_by_role_and_label(Role::Slider, d.label).focus();
        h.run();
        h.key_press(egui::Key::ArrowRight);
        h.run();
        let right = check(&h, "arrow right", 1);
        assert!(right > down, "{}: arrow right {down} -> {right}", d.key);
        if d.is_stepped() {
            assert_eq!(right, down + 1.0, "{}: one key press is one step", d.key);
        }
        h.key_press(egui::Key::ArrowLeft);
        h.run();
        assert!(check(&h, "arrow left", 1) < right);
        // Text: the control's own text for a value parses back to it.
        let want = d.sanitize_plain(d.to_plain(0.31)).unwrap();
        type_value(&mut h, d.label, &d.format_plain(want));
        let typed = check(&h, "text", 1);
        let tolerance = if d.is_stepped() { 0.0 } else { 0.02 * (d.max - d.min).abs().max(want.abs()) };
        assert!((typed - want).abs() <= tolerance, "{}: typed {:?}, got {typed}", d.key, d.format_plain(want));
        // Double click on the name: back to the default, exactly.
        let at = h.get_by_role_and_label(Role::Label, d.label).rect().center();
        double_click(&mut h, at);
        assert_eq!(h.state().port.take_events(), gesture(id, d.default), "{}", d.key);
        assert_eq!(value(&h, id), d.default);
        // A single click on the name does nothing.
        h.get_by_role_and_label(Role::Label, d.label).click();
        h.run();
        assert!(h.state().port.take_events().is_empty());
        // The slider says what it does.
        h.get_by_role_and_label(Role::Slider, d.label).hover();
        h.run_steps(30);
        assert!(has_text(&h, d.tooltip), "{}: the tooltip is the schema's", d.key);
        h.remove_cursor();
        h.run_steps(3);
    }
    // Tab moves the focus to another control.
    h.get_by_role_and_label(Role::Slider, "Feed F").focus();
    h.run();
    assert!(h.get_by_role_and_label(Role::Slider, "Feed F").is_focused());
    h.key_press(egui::Key::Tab);
    h.run();
    assert!(!h.get_by_role_and_label(Role::Slider, "Feed F").is_focused());
}

#[test]
fn the_three_switches_are_whole_gestures_from_pointer_and_keyboard_and_reset_by_their_names() {
    let mut h = harness(Fixture::new(true));
    let port = h.state().port.clone();
    // Engine: one click, one complete edit; the header and the readout view follow.
    h.get_by_label("Engine Spectrum").click();
    h.run();
    assert_eq!(port.take_events(), gesture(P::Mode, 1.0));
    assert!(has_label(&h, "Next note: Spectrum"));
    assert_eq!(h.state().ui.readout_tab(), Mode::Spectrum);
    assert_eq!(h.state().ui.control_rect(P::Mode), h.state().ui.mode_button_rect(Mode::Spectrum));
    // The selected one again: nothing.
    h.get_by_label("Engine Spectrum").click();
    h.run();
    assert!(port.take_events().is_empty());
    // By keyboard.
    h.get_by_label("Engine Colony").focus();
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(port.take_events(), gesture(P::Mode, 2.0));
    // Scan Path.
    h.get_by_label("Path Figure Eight").click();
    h.run();
    assert_eq!(port.take_events(), gesture(P::ScanPath, 1.0));
    h.get_by_label("Path Trefoil Trace").focus();
    h.run();
    h.key_press(egui::Key::Space);
    h.run();
    assert_eq!(port.take_events(), gesture(P::ScanPath, 2.0));
    assert_eq!(h.state().ui.control_rect(P::ScanPath), h.state().ui.path_button_rect(ScanPath::Trefoil));
    // Freeze.
    h.get_by_label("Freeze Field switch").click();
    h.run();
    assert_eq!(port.take_events(), gesture(P::Freeze, 1.0));
    assert!(has_label(&h, "chemistry and injection stopped"));
    h.get_by_label("Freeze Field switch").focus();
    h.run();
    h.key_press(egui::Key::Space);
    h.run();
    assert_eq!(port.take_events(), gesture(P::Freeze, 0.0));
    assert!(has_label(&h, "the field evolves"));
    // A double click on the name of each: back to the default.
    for (id, away) in [(P::Mode, 2.0), (P::ScanPath, 2.0), (P::Freeze, 1.0)] {
        port.host_sets(id, away);
        h.run();
        let at = h.get_by_role_and_label(Role::Label, id.desc().label).rect().center();
        double_click(&mut h, at);
        assert_eq!(port.take_events(), gesture(id, id.desc().default), "{id:?}");
    }
}

#[test]
fn typed_values_take_units_clamp_and_reject_nonsense() {
    let mut h = harness(Fixture::new(true));
    type_value(&mut h, "Attack", "1.5 s");
    assert_eq!(value(&h, P::Attack), 1500.0);
    type_value(&mut h, "Evolution Rate", "240 t/s");
    assert_eq!(value(&h, P::Evolution), 240.0);
    type_value(&mut h, "Output", "-12 dB");
    assert_eq!(value(&h, P::OutputDb), -12.0);
    type_value(&mut h, "Seed", "77.6");
    assert_eq!(value(&h, P::Seed), 78.0, "a seed is a whole number");
    type_value(&mut h, "Release", "90 s");
    assert_eq!(value(&h, P::Release), 20_000.0, "out of range is clamped to the end");
    type_value(&mut h, "Resonance Decay", "500 ms");
    assert_eq!(value(&h, P::ColonyDecay), 0.5);
    type_value(&mut h, "Injection Radius", "5 cells");
    assert_eq!(value(&h, P::InjectRadius), 5.0);
    type_value(&mut h, "Feed F", "0.022");
    assert_eq!(value(&h, P::Feed), 0.022);
    let events = h.state().port.take_events();
    assert!(well_formed(&events) && begins(&events) == 8, "{events:?}");
    // Nonsense changes nothing and says so.
    let before = values(&h);
    type_value(&mut h, "Kill k", "lots");
    assert_eq!(values(&h), before);
    assert!(h.state().port.take_events().is_empty());
    assert!(has_text(&h, "is not a value for Kill k"), "status: {}", h.state().ui.status);
    // A unit that is not the control's is nonsense too.
    type_value(&mut h, "Output", "3 ms");
    assert_eq!(values(&h), before);
    // Escape, or an empty field, cancels.
    let at = value_field_rect(&h, "Kill k").center();
    click_at(&mut h, at);
    h.run_steps(3);
    h.get_by_role_and_label(Role::TextInput, "Kill k").type_text("0.05");
    h.run();
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(values(&h), before);
    assert!(h.query_by_role_and_label(Role::TextInput, "Kill k").is_none(), "the field closed");
    assert!(h.state().port.take_events().is_empty());
}

#[test]
fn the_engine_selector_is_latched_and_the_counts_are_the_engines() {
    let mut h = harness(Fixture::new(true));
    let port = h.state().port.clone();
    assert!(has_label(&h, "Sounding now: audio not running"), "no count is invented before audio runs");
    let mut rig = Rig::new(&ParamValues::default(), 48_000.0);
    rig.note_on(48, 1.0);
    let m = rig.run(&mut h, 8);
    assert_eq!((m.scan_voices, m.spectrum_voices, m.colony_voices), (1, 0, 0));
    assert!(has_label(&h, "Sounding now: Scan 1 · Spectrum 0 · Colony 0"));
    // The selector changes what the next note plays; the sounding note keeps its engine.
    h.get_by_label("Engine Colony").click();
    h.run();
    assert_eq!(port.take_events(), gesture(P::Mode, 2.0));
    rig.param(P::Mode, value(&h, P::Mode));
    let m = rig.run(&mut h, 8);
    assert_eq!((m.scan_voices, m.colony_voices), (1, 0), "nothing happened to the sounding note");
    assert!(has_label(&h, "Next note: Colony") && has_label(&h, NEXT_NOTE));
    assert!(
        has_label(&h, "the next note plays Colony")
            && has_label(&h, "affects Scan notes only")
            && has_label(&h, "affects Spectrum notes only")
    );
    rig.note_on(60, 1.0);
    let m = rig.run(&mut h, 8);
    assert_eq!((m.scan_voices, m.spectrum_voices, m.colony_voices), (1, 0, 1));
    assert!(has_label(&h, "Sounding now: Scan 1 · Spectrum 0 · Colony 1"));
    h.get_by_label("Engine Spectrum").click();
    h.run();
    rig.param(P::Mode, value(&h, P::Mode));
    rig.note_on(72, 1.0);
    rig.run(&mut h, 8);
    assert!(has_label(&h, "Sounding now: Scan 1 · Spectrum 1 · Colony 1"), "three engines on one field at once");
    // The controls of the engines that are not selected still work.
    port.take_events();
    let (from, to) = slider_points(&h, "Inharmonicity", 0.2, 0.8);
    drag(&mut h, from, to);
    let events = port.take_events();
    assert!(well_formed(&events) && sets(&events) == vec![P::ColonyInharm], "{events:?}");
}

#[test]
fn reseed_is_the_next_seed_through_one_host_gesture() {
    let mut h = harness(Fixture::new(true));
    let port = h.state().port.clone();
    let mut rig = Rig::new(&ParamValues::default(), 48_000.0);
    rig.run(&mut h, 20);
    let overlay = h.state().ui.field_overlay().unwrap().clone();
    assert_eq!(h.state().ui.field_frame().unwrap().word(at::SEED), 2026);
    port.take_events();
    h.get_by_label("Reseed").click();
    h.run();
    assert_eq!(port.take_events(), gesture(P::Seed, 2027.0), "one ordinary edit: nothing is random, nothing is hidden from the host");
    assert_eq!(h.state().ui.reseed_rect(), Some(h.get_by_label("Reseed").rect()));
    // The editor does not touch the field: it starts again when the engine gets the parameter.
    rig.run(&mut h, 20);
    assert_eq!(h.state().ui.field_frame().unwrap().word(at::SEED), 2026, "nothing reseeds behind the host's back");
    rig.param(P::Seed, value(&h, P::Seed));
    rig.run(&mut h, 20);
    let frame = h.state().ui.field_frame().unwrap();
    assert_eq!(frame.word(at::SEED), 2027);
    assert!(has_text(&h, "seed 2027"));
    let rect = h.state().ui.field_rect().unwrap();
    let seeds = &h.state().ui.field_overlay().unwrap().seeds;
    assert_ne!(*seeds, overlay.seeds, "the six patches moved");
    for (drawn, patch) in seeds.iter().zip(patches(2027).iter()) {
        assert!(close(drawn.0, screen(rect, patch.x, patch.y)), "{drawn:?} {patch:?}");
    }
    // Twice more, then the end of the range wraps to 0.
    for want in [2028.0, 2029.0] {
        h.get_by_label("Reseed").click();
        h.run();
        assert_eq!(port.take_events(), gesture(P::Seed, want));
    }
    port.host_sets(P::Seed, 65_535.0);
    h.run();
    h.get_by_label("Reseed").focus();
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(port.take_events(), gesture(P::Seed, 0.0), "65535 + 1 is 0");
    // A typed seed is a gesture like any other.
    type_value(&mut h, "Seed", "4242");
    assert_eq!(port.take_events(), gesture(P::Seed, 4242.0));
}

/// The preset changes only what differs, each as a complete gesture, all in
/// the frame of the click, through the same port as any other edit.
#[test]
fn choosing_presets_reports_exactly_the_changed_parameters_in_one_frame() {
    let mut h = harness(Fixture::new(true));
    for preset in FACTORY.iter() {
        // Every factory preset is a valid patch with a name the picker can show.
        assert!(preset.values().is_valid() && !preset.name.is_empty() && !preset.description.is_empty(), "{}", preset.name);
        let before = values(&h);
        h.state().port.take_events();
        choose_preset(&mut h, preset.name);
        let want = preset.values();
        let events = h.state().port.take_events();
        let changed: Vec<P> = P::ALL.iter().copied().filter(|id| before.get(*id) != want.get(*id)).collect();
        let expected: Vec<PortEvent> = changed.iter().flat_map(|id| gesture(*id, want.get(*id))).collect();
        assert_eq!(events, expected, "{}: every changed parameter once, in schema order, nothing else", preset.name);
        assert_eq!(values(&h), want, "{}: exact factory data", preset.name);
        assert!(has_text(&h, &format!("Loaded {}", preset.name)));
        h.get_by_role_and_label(Role::ComboBox, &format!("Preset: {}", preset.name));
        assert!(has_label(&h, &format!("Next note: {}", preset.mode().name())), "the preset's engine is shown");
        // Selecting the preset that is already loaded sends nothing.
        choose_preset(&mut h, preset.name);
        assert!(h.state().port.take_events().is_empty());
    }
    // From a patch that shares no value with a preset, all twenty-seven are sent, in the one frame of the click.
    let first = FACTORY[0].values();
    let odd = ParamValues(std::array::from_fn(|i| {
        let d = &DESCRIPTORS[i];
        let v = d.sanitize_plain(d.to_plain(0.777)).unwrap();
        if v == first.0[i] {
            d.sanitize_plain(d.to_plain(0.123)).unwrap()
        } else {
            v
        }
    }));
    h.state().port.host_restores(&odd);
    h.run();
    h.get_by_role_and_label(Role::ComboBox, "Preset: Custom patch");
    h.get_by_role(Role::ComboBox).click();
    h.run();
    h.get_by_label(FACTORY[0].name).scroll_to_me();
    h.run_steps(10);
    h.state().port.take_events();
    h.get_by_label(FACTORY[0].name).click();
    h.step();
    let events = h.state().port.take_events();
    assert_eq!(sets(&events), P::ALL.to_vec(), "all 40 values are applied as gestures");
    assert!(well_formed(&events) && begins(&events) == PARAM_COUNT && events.len() == 3 * PARAM_COUNT);
    assert_eq!(values(&h), first, "the whole patch was there after one frame");
    h.run();
    assert!(h.state().port.take_events().is_empty(), "and nothing trickles in afterwards");
    // The picker groups the presets by the engine they play.
    h.get_by_role(Role::ComboBox).click();
    h.run();
    for mode in Mode::ALL {
        assert_eq!(has_label(&h, &format!("{} presets", mode.name())), FACTORY.iter().any(|p| p.mode() == mode), "{mode:?}");
    }
    for preset in FACTORY.iter() {
        assert!(has_label(&h, preset.name), "{} is in the list", preset.name);
    }
    // The ten worlds have a group of their own (ADR 0009).
    assert!(has_label(&h, "World presets"));
    for preset in mor_core::presets::WORLD.iter() {
        assert!(has_label(&h, preset.name), "{} is in the list", preset.name);
    }
    // The diagnostic fixtures are not creative presets: they are not offered.
    for fixture in mor_core::presets::DIAGNOSTIC.iter() {
        assert!(!has_text(&h, fixture.name), "{} must not be in the factory menu", fixture.name);
        assert!(FACTORY.iter().all(|p| p.name != fixture.name));
    }
    assert!(
        FACTORY.len() >= 18 && Mode::ALL.iter().all(|m| FACTORY.iter().filter(|p| p.mode() == *m).count() >= 6),
        "six presets an engine"
    );
    h.key_press(egui::Key::Escape);
    h.run();
    // An edit makes it a custom patch; the selector says so.
    let (from, to) = slider_points(&h, "Stereo Width", 0.2, 0.8);
    drag(&mut h, from, to);
    h.get_by_role_and_label(Role::ComboBox, "Preset: Custom patch");
}

#[test]
fn host_automation_and_restores_show_up_and_are_never_echoed() {
    let mut h = harness(Fixture::new(true));
    h.state().port.host_sets(P::Evolution, 275.0);
    h.state().port.host_sets(P::Attack, 1500.0);
    h.state().port.host_sets(P::Mode, 2.0);
    h.state().port.host_sets(P::Freeze, 1.0);
    h.state().port.host_sets(P::ScanPath, 1.0);
    h.state().port.host_sets(P::DiffusionRatio, 0.25);
    h.run_steps(5);
    assert!(h.state().port.take_events().is_empty(), "a host change must not come back as an edit");
    assert!(has_text(&h, "Evolution Rate value 275.0 t/s"), "the read-out follows the host");
    assert!(has_text(&h, "Attack value 1.50 s"));
    assert!(has_label(&h, "Next note: Colony") && has_label(&h, "chemistry and injection stopped"));
    assert!(has_label(&h, "Dv = Diffusion U × V:U = 0.0400"), "the resulting Dv follows");
    assert_eq!(h.state().ui.control_rect(P::ScanPath), h.state().ui.path_button_rect(ScanPath::FigureEight));
    assert_eq!(h.state().ui.readout_tab(), Mode::Colony, "the readout view follows the engine");
    h.get_by_role_and_label(Role::ComboBox, "Preset: Custom patch");
    // A whole-state restore.
    let restored = FACTORY[0].values().with(P::Seed, 777.0).with(P::Mode, 1.0);
    h.state().port.host_restores(&restored);
    h.run_steps(5);
    assert!(h.state().port.take_events().is_empty());
    assert!(has_text(&h, "The host restored a state"));
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(INITIAL_SIZE.0 as f32, INITIAL_SIZE.1 as f32)).shrink(4.0);
    assert!(screen.contains_rect(h.get_by_label("The host restored a state").rect()), "the message is clipped");
    assert!(has_text(&h, "Seed value 777") && has_label(&h, "Next note: Spectrum"));
    // No audio is running: the picture is the preview of the restored patch.
    let frame = h.state().ui.field_frame().unwrap();
    assert!(frame.has(flags::PREVIEW) && frame.word(at::SEED) == 777);
}

#[test]
fn a_restore_during_a_drag_ends_the_gesture_and_wins() {
    let mut h = harness(Fixture::new(true));
    let (from, to) = slider_points(&h, "Field Blend", 0.2, 0.9);
    press(&mut h, from);
    let mid = from + (to - from) * 0.5;
    move_to(&mut h, from, mid);
    assert_eq!(h.state().ui.dragging(), Some(P::FieldBlend));
    // The host restores a state while the button is still down.
    let restored = ParamValues::default().with(P::FieldBlend, 0.123);
    h.state().port.host_restores(&restored);
    h.run();
    let so_far = h.state().port.take_events();
    assert_eq!(so_far.last(), Some(&PortEvent::End(P::FieldBlend)), "the open gesture is ended at once");
    assert!(well_formed(&so_far));
    // The user keeps moving and then lets go: the abandoned drag sends nothing more.
    move_to(&mut h, mid, to);
    release(&mut h, to);
    assert!(h.state().port.take_events().is_empty(), "the rest of an interrupted drag is ignored");
    assert_eq!(value(&h, P::FieldBlend), 0.123, "the restored value stands");
    // A new drag works normally again.
    let (from, to) = slider_points(&h, "Field Blend", 0.2, 0.9);
    drag(&mut h, from, to);
    let events = h.state().port.take_events();
    assert!(well_formed(&events) && begins(&events) == 1);
    assert!(value(&h, P::FieldBlend) > 0.5);
    // A restore also closes an open value field.
    let at = value_field_rect(&h, "Evolution Rate").center();
    click_at(&mut h, at);
    h.run_steps(3);
    h.get_by_role_and_label(Role::TextInput, "Evolution Rate");
    h.state().port.host_restores(&restored);
    h.run_steps(2);
    assert!(h.query_by_role_and_label(Role::TextInput, "Evolution Rate").is_none());
}

#[test]
fn a_full_edit_queue_is_visible_and_breaks_nothing() {
    let odd = ParamValues::default().with(P::Seed, 9.0).with(P::Feed, 0.05);
    let mut h = harness(Fixture::with_values(&odd, true));
    h.state().port.refuse.store(true, Ordering::Relaxed);
    let before = values(&h);
    let (from, to) = slider_points(&h, "Evolution Rate", 0.2, 0.9);
    drag(&mut h, from, to);
    h.get_by_label("Engine Colony").click();
    h.run();
    h.get_by_label("Reseed").click();
    h.run();
    h.get_by_label("Freeze Field switch").click();
    h.run();
    let at = h.get_by_role_and_label(Role::Slider, "Feed F").rect().center();
    wheel(&mut h, at, true);
    type_value(&mut h, "Seed", "7");
    assert!(h.state().port.take_events().is_empty(), "a refused gesture sends no values and no end");
    assert_eq!(values(&h), before);
    assert!(has_text(&h, "not taking edits"), "the user is told");
    assert!(has_text(&h, "edit(s) rejected"), "and the count stays visible");
    // The queue may have room for a gesture's begin and end but not its value:
    // that preset is not loaded either.
    h.state().port.refuse.store(false, Ordering::Relaxed);
    h.state().port.refuse_values.store(true, Ordering::Relaxed);
    let name = FACTORY[0].name;
    choose_preset(&mut h, name);
    assert_eq!(values(&h), before);
    assert!(!has_text(&h, &format!("Loaded {name}")), "a patch whose values were refused must not be reported as loaded");
    assert!(has_text(&h, "Not loaded completely"));
    h.state().port.refuse_values.store(false, Ordering::Relaxed);
    let _ = h.state().port.take_events();
    h.state().port.refuse.store(true, Ordering::Relaxed);
    h.get_by_label(">").click();
    h.run();
    assert_eq!(values(&h), before);
    assert!(!has_text(&h, &format!("Loaded {name}")));
    // When the plugin takes edits again, the editor works again.
    h.state().port.refuse.store(false, Ordering::Relaxed);
    let (from, to) = slider_points(&h, "Evolution Rate", 0.2, 0.9);
    drag(&mut h, from, to);
    let events = h.state().port.take_events();
    assert!(well_formed(&events) && begins(&events) == 1, "{events:?}");
}

#[test]
fn closing_in_the_middle_of_a_drag_ends_the_gesture_and_stops_the_pictures() {
    let mut h = harness(Fixture::new(true));
    let port = h.state().port.clone();
    assert!(port.telemetry.as_ref().unwrap().is_enabled(), "an open editor asks for telemetry");
    let (from, to) = slider_points(&h, "Stereo Width", 0.2, 0.9);
    press(&mut h, from);
    move_to(&mut h, from, to);
    h.state_mut().ui.closing(port.as_ref());
    let events = port.take_events();
    assert!(well_formed(&events), "the host is not left with an open gesture: {events:?}");
    assert_eq!(events.last(), Some(&PortEvent::End(P::Width)));
    assert!(!port.telemetry.as_ref().unwrap().is_enabled(), "a closed editor asks for none");
    // Closing with nothing open sends nothing.
    h.state_mut().ui.closing(port.as_ref());
    assert!(port.take_events().is_empty());
    // A port without telemetry is fine too.
    let mut ui = EditorUi::new();
    ui.closing(&LoopbackPort::new(&ParamValues::default(), false));
}

#[test]
fn the_panic_button_asks_the_plugin_once_and_changes_no_value() {
    let mut h = harness(Fixture::new(true));
    let before = values(&h);
    h.get_by_label("Panic").click();
    h.run();
    let port = h.state().port.clone();
    assert_eq!(port.panics.load(Ordering::Acquire), 1, "one press, one request");
    assert!(port.take_events().is_empty(), "panic is not a parameter edit");
    assert_eq!(values(&h), before);
    assert!(has_text(&h, "Panic: every note was silenced"));
    // The message is in view at the default size (it used to be cut off by the window's lower edge).
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(INITIAL_SIZE.0 as f32, INITIAL_SIZE.1 as f32)).shrink(4.0);
    assert!(screen.contains_rect(h.get_by_label("Panic: every note was silenced").rect()), "the message is clipped");
    h.run_steps(10);
    assert_eq!(port.panics.load(Ordering::Acquire), 1, "it is not repeated by later frames");
    assert_eq!(h.state().ui.panic_rect(), Some(h.get_by_label("Panic").rect()));
}

/// Before the audio thread has published anything, the picture is the
/// engine's own initial field of the patch, and it says so.
#[test]
fn before_any_audio_the_field_is_the_labelled_preview_of_the_patch() {
    let patch = ParamValues::default().with(P::Seed, 4242.0);
    let mut h = harness(Fixture::with_values(&patch, true));
    let mut want = FieldFrame::new();
    preview_frame(&patch, &mut want);
    {
        let ui = &h.state().ui;
        assert_eq!(ui.field_source(), Source::Preview);
        assert_eq!(ui.frames_received(), 0);
        assert_eq!(ui.field_frame().unwrap().words(), want.words(), "the prepared initial field of this patch, nothing else");
        assert!(want.has(flags::PREVIEW) && want.word(at::SEED) == 4242 && want.tick() == 0 && want.model_time() == 0.0);
        assert_picture_is(ui, &want, Layer::V);
    }
    assert!(has_label(&h, LABEL_PREVIEW) && !has_label(&h, LABEL_EVOLVING) && !has_label(&h, LABEL_HELD));
    assert!(has_text(&h, "model time 0.0") && has_text(&h, "tick 0") && has_text(&h, "seed 4242"));
    // It does not move with the editor's clock.
    let (uploads, pixels) = (h.state().ui.field_uploads(), h.state().ui.field_pixels().to_vec());
    h.run_steps(120);
    assert_eq!(h.state().ui.field_uploads(), uploads);
    assert_eq!(h.state().ui.field_pixels(), &pixels[..]);
    assert!(has_text(&h, "model time 0.0"));
    // It follows the patch: another seed, another initial field.
    h.state().port.host_sets(P::Seed, 7.0);
    h.run_steps(4);
    preview_frame(&patch.with(P::Seed, 7.0), &mut want);
    assert_eq!(h.state().ui.field_frame().unwrap().words(), want.words());
    assert_ne!(h.state().ui.field_pixels(), &pixels[..]);
    assert_picture_is(&h.state().ui, &want, Layer::V);
    // An instance with no telemetry path shows the same preview and never calls it live.
    let h2 = harness(Fixture::with_values(&patch, false));
    assert!(has_label(&h2, LABEL_PREVIEW) && !has_label(&h2, LABEL_EVOLVING));
    assert_eq!(h2.state().ui.field_source(), Source::Preview);
    // The first frame of the audio thread replaces the preview, and the label goes.
    let mut rig = Rig::new(&patch.with(P::Seed, 7.0), 48_000.0);
    rig.run(&mut h, 2);
    assert_eq!(h.state().ui.field_source(), Source::Live);
    assert!(!h.state().ui.field_frame().unwrap().has(flags::PREVIEW));
    assert!(!has_label(&h, LABEL_PREVIEW) && has_label(&h, LABEL_EVOLVING));
}

/// The field view draws the audio thread's field: the frame on screen is the
/// engine's frame word for word, the picture is that frame cell for cell, it
/// changes when the field changes and only then.
#[test]
fn the_field_view_draws_the_production_field_and_nothing_else() {
    let patch = ParamValues::default();
    let mut h = harness(Fixture::with_values(&patch, true));
    let port = h.state().port.clone();
    let mut rig = Rig::new(&patch, 48_000.0);
    let (mut frames, mut changed) = (0, 0);
    let mut ticks: Vec<u64> = Vec::new();
    for block in 0..500usize {
        match block {
            10 => rig.note_on(60, 1.0),
            90 => rig.note_on(43, 0.6),
            200 => rig.note_off(60),
            260 => rig.note_on(79, 0.9),
            _ => {}
        }
        rig.block(&port);
        let (received, uploads) = (h.state().ui.frames_received(), h.state().ui.field_uploads());
        let pixels = h.state().ui.field_pixels().to_vec();
        h.run_steps(1);
        let ui = &h.state().ui;
        if ui.frames_received() > received {
            // The frame was published after this block: it is the engine's field as it is now.
            let engine_frame = rig.frame();
            let shown = ui.field_frame().unwrap();
            assert_eq!(shown.words(), engine_frame.words(), "block {block}: the frame on screen is the engine's");
            assert_eq!(shown.tick(), rig.engine.ticks());
            assert_eq!(ui.field_source(), Source::Live);
            assert_eq!(ui.field_uploads(), uploads + 1, "one new frame, one new picture");
            // And the picture is the engine's field itself, cell for cell.
            let (u, v) = (rig.engine.field().u(), rig.engine.field().v());
            for (x, y) in [(0usize, 0usize), (63, 63), (17, 40), (32, 32), (5, 58)] {
                assert_eq!(shown.v(x, y), v[y * N + x] as f32);
                assert_eq!(shown.u(x, y), u[y * N + x] as f32);
                assert_eq!(ui.field_pixels()[pixel_index(x, y)], palette((v[y * N + x] as f32 / 0.5).clamp(0.0, 1.0)), "cell ({x}, {y})");
            }
            if frames % 8 == 0 {
                assert_picture_is(ui, &engine_frame, Layer::V);
            }
            changed += usize::from(ui.field_pixels() != &pixels[..]);
            ticks.push(shown.tick());
            frames += 1;
            assert!(has_text(&h, &format!("tick {}", rig.engine.ticks())), "the tick count on screen is the engine's");
        } else {
            assert_eq!(ui.field_uploads(), uploads, "block {block}: no new frame, no new picture");
            assert_eq!(ui.field_pixels(), &pixels[..]);
        }
    }
    // 500 blocks of 256 frames at 48 kHz are 160 field ticks: a frame every second tick.
    assert!((78..=81).contains(&frames), "{frames} frames");
    assert!(ticks.windows(2).all(|w| w[1] == w[0] + 2), "every second tick, none skipped: {ticks:?}");
    assert!(changed >= frames - 2, "the evolving field changed the picture {changed} times in {frames} frames");
    assert_eq!(h.state().ui.frames_dropped(), 0);
    assert_eq!(h.state().ui.telemetry_gaps(), 0);

    // The other layers are the same frame through another quantity.
    rig.run_to_frame(&mut h);
    let frame = rig.frame();
    assert_eq!(h.state().ui.field_frame().unwrap().words(), frame.words());
    for (name, layer) in [("Field layer U", Layer::U), ("Field layer Blend q", Layer::Blend), ("Field layer V", Layer::V)] {
        let uploads = h.state().ui.field_uploads();
        h.get_by_label(name).click();
        h.run();
        assert_eq!(h.state().ui.field_uploads(), uploads + 1, "{name}");
        assert_picture_is(&h.state().ui, &frame, layer);
        assert_eq!(h.state().ui.field_frame().unwrap().words(), frame.words(), "the palette and the layer never change the frame");
    }
    assert!(port.take_events().is_empty(), "looking at the field is not an edit");

    // No audio, no movement: the editor's clock runs on, the picture stays.
    let before = (h.state().ui.field_uploads(), h.state().ui.field_pixels().to_vec(), h.state().ui.field_overlay().unwrap().clone());
    for step in 0..(STALE_FRAMES as usize + 60) {
        h.run_steps(1);
        let ui = &h.state().ui;
        assert_eq!(ui.field_uploads(), before.0, "frame {step}: nothing is animated by the editor's own time");
        assert_eq!(ui.field_pixels(), &before.1[..]);
        assert_eq!(ui.field_overlay().unwrap(), &before.2, "the overlay does not move either");
        assert_eq!(ui.field_frame().unwrap().words(), frame.words());
    }
    assert_eq!(h.state().ui.field_source(), Source::Held);
    assert!(has_label(&h, LABEL_HELD) && !has_label(&h, LABEL_EVOLVING), "a field nobody advances is not called evolving");
    // Audio again: live again.
    rig.run_to_frame(&mut h);
    assert_eq!(h.state().ui.field_source(), Source::Live);
    assert!(has_label(&h, LABEL_EVOLVING) && !has_label(&h, LABEL_HELD));
    assert_eq!(h.state().ui.field_frame().unwrap().words(), rig.frame().words());
}

/// The overlay is the frame's own data: the notes' injections where the keys
/// are, with their radius, dose and age in field ticks; the six seed
/// patches; the two scan paths.
#[test]
fn the_injection_overlay_the_seeds_and_the_scan_paths_match_the_frame() {
    let patch = ParamValues::default().with(P::Injection, 0.5).with(P::InjectRadius, 5.0);
    let mut h = harness(Fixture::with_values(&patch, true));
    let port = h.state().port.clone();
    let mut rig = Rig::new(&patch, 48_000.0);
    rig.run(&mut h, 14);
    assert!(h.state().ui.field_overlay().unwrap().marks.is_empty(), "no note, no mark");
    rig.note_on(60, 1.0);
    rig.run(&mut h, 30);
    rig.note_on(43, 0.5);
    rig.run(&mut h, 14);
    let rect = h.state().ui.field_rect().unwrap();
    let cell = rect.width() / 64.0;
    {
        let ui = &h.state().ui;
        let frame = ui.field_frame().unwrap();
        let marks = &ui.field_overlay().unwrap().marks;
        assert_eq!(marks.len(), 2);
        // Newest first: key 43 at half velocity, then key 60.
        for ((centre, radius, mark), (key, velocity)) in marks.iter().zip([(43u8, 0.5f32), (60, 1.0)]) {
            let (kx, ky) = key_position(key);
            assert!(close(*centre, screen(rect, kx, ky)), "key {key}: drawn at {centre:?}");
            assert!(rect.contains(*centre));
            assert!((radius - 5.0 * cell).abs() < 1e-3, "Injection Radius 5 cells: {radius}");
            assert!((mark.amount - 0.5 * velocity).abs() < 1e-6, "dose = Injection × velocity: {}", mark.amount);
            assert!(mark.age < 40 && (mark.fade - (1.0 - mark.age as f32 / MARK_FADE_TICKS as f32)).abs() < 1e-6);
        }
        assert!(marks[0].2.age < marks[1].2.age && marks[0].2.fade > marks[1].2.fade, "the older note has faded further");
        // They are the frame's own records.
        let recorded: Vec<(f32, f32, f32, f32)> =
            (0..8).map(|i| frame.mark(i)).filter(|m| m.3 > 0.0).map(|m| (m.0, m.1, m.2, m.3)).collect();
        assert_eq!(recorded.len(), 2);
        for (_, _, mark) in marks {
            assert!(recorded.contains(&(mark.x, mark.y, mark.radius, mark.amount)));
        }
        // The six patches of the frame's seed.
        let seeds = &ui.field_overlay().unwrap().seeds;
        assert_eq!(seeds.len(), 6);
        for (drawn, patch) in seeds.iter().zip(patches(2026).iter()) {
            assert!(
                close(drawn.0, screen(rect, patch.x, patch.y)) && (drawn.1 - patch.radius as f32 * cell).abs() < 1e-3,
                "{drawn:?} {patch:?}"
            );
        }
    }
    // Age is field time: it grows with the ticks of the frames, and after four seconds the marks are gone.
    let age_before = h.state().ui.field_overlay().unwrap().marks[0].2.age;
    let tick_before = h.state().ui.field_frame().unwrap().tick();
    rig.run(&mut h, 100);
    let ui = &h.state().ui;
    assert_eq!(ui.field_overlay().unwrap().marks[0].2.age as u64 - age_before as u64, ui.field_frame().unwrap().tick() - tick_before);
    rig.run(&mut h, 800);
    assert!(h.state().ui.field_overlay().unwrap().marks.is_empty(), "older than {MARK_FADE_TICKS} ticks");
    assert!((0..8).any(|i| h.state().ui.field_frame().unwrap().mark(i).3 > 0.0), "the frame still remembers them");
    // A note that does not inject leaves no mark: Injection 0, and a frozen field.
    rig.param(P::Injection, 0.0);
    rig.note_on(72, 1.0);
    rig.run(&mut h, 20);
    assert!(h.state().ui.field_overlay().unwrap().marks.is_empty());
    rig.param(P::Injection, 0.5);
    rig.param(P::Freeze, 1.0);
    rig.run(&mut h, 10);
    rig.note_on(74, 1.0);
    rig.run(&mut h, 20);
    assert!(h.state().ui.field_overlay().unwrap().marks.is_empty(), "a frozen field takes no injection");
    rig.param(P::Freeze, 0.0);
    rig.note_on(76, 1.0);
    rig.run(&mut h, 20);
    assert_eq!(h.state().ui.field_overlay().unwrap().marks.len(), 1);

    // The scan paths: the default circle, the two channels 0.1 × Width apart either way.
    // The points of a channel's path that are inside the picture, in order. (Where the path wraps, each
    // piece also has one point just outside, so that its clipped line reaches the edge.)
    let path_points = |h: &Harness<'_, Fixture>, channel: usize| -> Vec<egui::Pos2> {
        let runs = &h.state().ui.field_overlay().unwrap().paths.as_ref().expect("Scan is selected")[channel];
        runs.iter().flatten().copied().filter(|p| rect.expand(0.01).contains(*p)).collect()
    };
    for (channel, side) in [(0usize, -1.0f64), (1, 1.0)] {
        let points = path_points(&h, channel);
        assert_eq!(points.len(), 257, "256 points and the first again: a closed path");
        let centre = screen(rect, (0.5 + side * STEREO_OFFSET * 0.3) * 64.0, 0.5 * 64.0);
        for p in &points {
            assert!(((*p - centre).length() - 0.32 * rect.width()).abs() < 0.05, "channel {channel}: {p:?} is not on the circle");
        }
        assert!(close(points[0], points[256]));
    }
    // Another path, off centre so that it wraps: every point is where the formula of the path puts it.
    for (id, v) in [(P::ScanPath, 1.0), (P::ScanX, 0.9), (P::ScanY, 0.2), (P::ScanRadius, 0.4), (P::Width, 1.0)] {
        port.host_sets(id, v);
        rig.param(id, v);
    }
    rig.run(&mut h, 200); // the geometry glides for 40 ms and then rests on the target
    {
        let frame = h.state().ui.field_frame().unwrap();
        assert_eq!(
            (frame.word(at::PATH), frame.f(at::SCAN_X), frame.f(at::SCAN_Y), frame.f(at::SCAN_RADIUS), frame.f(at::WIDTH)),
            (1, 0.9, 0.2, 0.4, 1.0)
        );
    }
    for (channel, side) in [(0usize, -1.0f64), (1, 1.0)] {
        let runs = h.state().ui.field_overlay().unwrap().paths.as_ref().unwrap()[channel].clone();
        assert!(runs.len() >= 2, "the path crosses the edge of the field and is cut there: {} run(s)", runs.len());
        let points = path_points(&h, channel);
        assert_eq!(points.len(), 257, "every point of the path once, and the first again");
        for (m, p) in points.iter().enumerate() {
            let t = std::f64::consts::TAU * (m % 256) as f64 / 256.0;
            // Figure Eight: (cx + r·sin t, cy + r·sin 2t), in field fractions.
            let (fx, fy) = (0.9 + side * STEREO_OFFSET + 0.4 * t.sin(), 0.2 + 0.4 * (2.0 * t).sin());
            assert!(close(*p, screen(rect, fx * 64.0, fy * 64.0)), "channel {channel}, point {m}: {p:?}");
        }
        for run in &runs {
            assert!(run.windows(2).all(|w| (w[0] - w[1]).length() < rect.width() / 4.0), "no line is drawn across the picture");
        }
    }
    // The trefoil trace, and Width 0: both channels read the same path.
    for (id, v) in [(P::ScanPath, 2.0), (P::ScanX, 0.5), (P::ScanY, 0.5), (P::ScanRadius, 0.3), (P::Width, 0.0)] {
        port.host_sets(id, v);
        rig.param(id, v);
    }
    rig.run(&mut h, 200);
    let (left, right) = (path_points(&h, 0), path_points(&h, 1));
    assert_eq!(left, right, "Width 0: one path");
    for (m, p) in left.iter().enumerate() {
        let t = std::f64::consts::TAU * (m % 256) as f64 / 256.0;
        let (fx, fy) = (0.5 + 0.3 * (2.0 * t).cos(), 0.5 + 0.3 * (3.0 * t).sin());
        assert!(close(*p, screen(rect, fx * 64.0, fy * 64.0)), "trefoil point {m}: {p:?}");
    }
    // A path the audio thread moves (ADR 0006): wandering, breathing, bent towards the trefoil, turned, and
    // cross-read by a second probe. The overlay draws what the frame says, point for point, by the path's
    // formula; the second probe's path is drawn around its own centre.
    assert!(h.state().ui.field_overlay().unwrap().probe.is_none(), "no second probe without Probe Cross");
    for (id, v) in [
        (P::ScanPath, 1.0),
        (P::MotionRate, 0.8),
        (P::ScanOrbit, 0.5),
        (P::ScanSpin, 1.0),
        (P::ScanMorph, 0.7),
        (P::ScanBreathe, 0.5),
        (P::ProbeCross, 0.4),
    ] {
        port.host_sets(id, v);
        rig.param(id, v);
    }
    let mut seen: Vec<(f32, f32, f32, f32)> = Vec::new();
    for round in 0..3 {
        rig.run(&mut h, 150);
        let frame = h.state().ui.field_frame().unwrap().clone();
        let (x, y, r) = (frame.f(at::SCAN_X) as f64, frame.f(at::SCAN_Y) as f64, frame.f(at::SCAN_RADIUS) as f64);
        let (morph, angle) = (frame.f(at::PATH_MORPH) as f64, frame.f(at::PATH_ANGLE) as f64);
        let (px, py) = (frame.f(at::PROBE_X) as f64, frame.f(at::PROBE_Y) as f64);
        assert_eq!((frame.word(at::PATH), frame.f(at::PROBE_CROSS)), (1, 0.4));
        assert!((0.0..=0.7).contains(&morph) && (0.0..1.0).contains(&angle), "round {round}: morph {morph}, angle {angle}");
        // The Figure Eight and the Trefoil, each turned by the angle, blended by the morph.
        let point = |cx: f64, cy: f64, m: usize| -> egui::Pos2 {
            let t = std::f64::consts::TAU * (m % 256) as f64 / 256.0;
            let (sin, cos) = (std::f64::consts::TAU * angle).sin_cos();
            let turn = |(a, b): (f64, f64)| (a * cos - b * sin, a * sin + b * cos);
            let (eight, trefoil) = (turn((t.sin(), (2.0 * t).sin())), turn(((2.0 * t).cos(), (3.0 * t).sin())));
            let shape = (eight.0 + morph * (trefoil.0 - eight.0), eight.1 + morph * (trefoil.1 - eight.1));
            screen(rect, (cx + r * shape.0) * 64.0, (cy + r * shape.1) * 64.0)
        };
        let path = path_points(&h, 0);
        assert_eq!(path.len(), 257, "round {round}");
        for (m, p) in path.iter().enumerate() {
            assert!(close(*p, point(x, y, m)), "round {round}, point {m}: {p:?}");
        }
        let probe: Vec<egui::Pos2> = h
            .state()
            .ui
            .field_overlay()
            .unwrap()
            .probe
            .as_ref()
            .expect("Probe Cross is up: the second probe is drawn")
            .iter()
            .flatten()
            .copied()
            .filter(|p| rect.expand(0.01).contains(*p))
            .collect();
        assert_eq!(probe.len(), 257, "round {round}");
        for (m, p) in probe.iter().enumerate() {
            assert!(close(*p, point(px, py, m)), "round {round}, probe point {m}: {p:?}");
        }
        // The second probe is about half the field away on both axes (its own wandering aside).
        assert!((px - x - 0.5).abs() < 0.26 && (py - y - 0.5).abs() < 0.26, "round {round}: probe at ({px}, {py}), path at ({x}, {y})");
        seen.push((frame.f(at::SCAN_X), frame.f(at::SCAN_RADIUS), frame.f(at::PATH_MORPH), frame.f(at::PATH_ANGLE)));
    }
    assert!(seen[0] != seen[1] && seen[1] != seen[2], "the path on screen moves with the audio thread's clock: {seen:?}");
    for id in [P::ScanOrbit, P::ScanSpin, P::ScanMorph, P::ScanBreathe, P::ProbeCross] {
        port.host_sets(id, 0.0);
        rig.param(id, 0.0);
    }
    rig.run(&mut h, 200);
    assert!(h.state().ui.field_overlay().unwrap().probe.is_none());
    // The paths belong to Scan: with another engine selected and no Scan note sounding there are none.
    rig.events.push(0, EventKind::AllSoundOff { channel: 0 });
    rig.run(&mut h, 40);
    for mode in [1.0, 2.0] {
        port.host_sets(P::Mode, mode);
        rig.param(P::Mode, mode);
        rig.run(&mut h, 8);
        assert!(h.state().ui.field_overlay().unwrap().paths.is_none(), "engine {mode}");
        assert_eq!(h.state().ui.field_overlay().unwrap().seeds.len(), 6, "the seeds stay");
    }
    // A Scan note that is still sounding keeps them on screen.
    port.host_sets(P::Mode, 0.0);
    rig.param(P::Mode, 0.0);
    rig.note_on(50, 1.0);
    rig.run(&mut h, 8);
    port.host_sets(P::Mode, 1.0);
    rig.param(P::Mode, 1.0);
    let m = rig.run(&mut h, 8);
    assert_eq!(m.scan_voices, 1);
    assert!(h.state().ui.field_overlay().unwrap().paths.is_some(), "a Scan voice still reads its path");
}

/// The state labels on screen, as the frame's flags and its source give them.
fn assert_labels(h: &Harness<'_, Fixture>, want: &[&str]) {
    let all = [LABEL_EVOLVING, LABEL_FROZEN, LABEL_STOPPED, LABEL_FAULT, LABEL_LOW_CONTRAST, LABEL_AFTER_GAP, LABEL_PREVIEW, LABEL_HELD];
    let shown: Vec<&str> = all.iter().copied().filter(|l| has_label(h, l)).collect();
    let mut want: Vec<&str> = want.to_vec();
    want.sort_by_key(|l| all.iter().position(|a| a == l));
    assert_eq!(shown, want, "flags {:#b}", h.state().ui.field_frame().unwrap().flags());
}

#[test]
fn the_status_labels_appear_exactly_when_the_frames_flags_say_so() {
    let patch = ParamValues::default();
    let mut h = harness(Fixture::with_values(&patch, true));
    let port = h.state().port.clone();
    assert_labels(&h, &[LABEL_PREVIEW]);
    let mut rig = Rig::new(&patch, 48_000.0);
    rig.note_on(57, 1.0);
    rig.run(&mut h, 20);
    assert_eq!(rig.engine.field_flags(), 0);
    assert_labels(&h, &[LABEL_EVOLVING]);
    // Frozen.
    rig.param(P::Freeze, 1.0);
    rig.run(&mut h, 14);
    assert_eq!(rig.engine.field_flags(), flags::FROZEN);
    assert_labels(&h, &[LABEL_FROZEN]);
    let frozen_time = h.state().ui.field_frame().unwrap().model_time();
    rig.run(&mut h, 30);
    assert_eq!(h.state().ui.field_frame().unwrap().model_time(), frozen_time, "and the model time on screen stands still");
    assert!(has_text(&h, "rate 0 t/s (0 steps × 0.5 × 60)"));
    rig.param(P::Freeze, 0.0);
    rig.run(&mut h, 14);
    assert_labels(&h, &[LABEL_EVOLVING]);
    // Stopped: Evolution Rate 0 (the control glides there in 40 ms).
    rig.param(P::Evolution, 0.0);
    rig.run(&mut h, 200);
    rig.run_to_frame(&mut h);
    assert_eq!(rig.engine.field_flags(), flags::STOPPED);
    assert_labels(&h, &[LABEL_STOPPED]);
    // Stopped and frozen at once: both are said.
    rig.param(P::Freeze, 1.0);
    rig.run(&mut h, 14);
    assert_labels(&h, &[LABEL_FROZEN, LABEL_STOPPED]);
    rig.param(P::Freeze, 0.0);
    rig.param(P::Evolution, 180.0);
    rig.run(&mut h, 200);
    assert_labels(&h, &[LABEL_EVOLVING]);
    // Low contrast: a uniform field (a legitimate state of the chemistry). Neutral wording, no fault.
    rig.engine.field_mut().set_cells(&vec![1.0; CELLS], &vec![0.0; CELLS]);
    rig.run(&mut h, 14);
    assert_eq!(rig.engine.field_flags(), flags::LOW_CONTRAST);
    assert_labels(&h, &[LABEL_EVOLVING, LABEL_LOW_CONTRAST]);
    assert!(has_text(&h, "contrast 0.000") && has_label(&h, "solver 0"), "a flat field is not a fault");
    assert!(h.state().ui.field_pixels().iter().all(|p| *p == palette(0.0)), "V is 0 everywhere, and drawn so");
    // A note brings contrast back (the field is shared: the note-on injects).
    rig.note_on(64, 1.0);
    rig.run(&mut h, 14);
    assert_labels(&h, &[LABEL_EVOLVING]);
    // A solver fault (injected: admitted settings never reach it). Evolution pauses on the last good field.
    rig.engine.field_mut().poison();
    let m = rig.run(&mut h, 14);
    assert_eq!((rig.engine.field_flags(), m.solver_faults), (flags::FAULT, 1));
    assert_labels(&h, &[LABEL_FAULT]);
    assert!(has_label(&h, "solver 1"), "the counter is on screen");
    let held = h.state().ui.field_frame().unwrap().model_time();
    rig.run(&mut h, 30);
    assert_eq!(h.state().ui.field_frame().unwrap().model_time(), held);
    // A new seed starts the field again.
    rig.param(P::Seed, 2027.0);
    rig.run(&mut h, 14);
    assert_labels(&h, &[LABEL_EVOLVING]);

    // A gap: the editor does not draw for a while, the ring fills, frames are dropped and counted.
    for _ in 0..80 {
        rig.block(&port);
    }
    let (dropped, _) = port.telemetry.as_ref().unwrap().dropped();
    assert!(dropped >= 5, "the ring of {FRAME_RING} did fill: {dropped} dropped");
    h.run_steps(1);
    assert_eq!(h.state().ui.frames_dropped(), dropped);
    assert_labels(&h, &[LABEL_EVOLVING]);
    assert!(has_text(&h, &format!("frames dropped {dropped}  gaps 0")), "the frames in the ring were whole; the count is shown");
    // The first frame that gets through after the loss is marked, and the editor says so for that frame.
    let mut seen_gap = false;
    for _ in 0..14 {
        rig.block(&port);
        let received = h.state().ui.frames_received();
        h.run_steps(1);
        if h.state().ui.frames_received() > received {
            let frame = h.state().ui.field_frame().unwrap();
            assert_eq!(words_without_gap_mark(frame), rig.frame().words().to_vec(), "the marked frame is still the engine's field");
            if !seen_gap {
                assert!(frame.has(flags::AFTER_GAP));
                assert_labels(&h, &[LABEL_EVOLVING, LABEL_AFTER_GAP]);
                assert!(has_text(&h, &format!("frames dropped {dropped}  gaps 1")));
                seen_gap = true;
            } else {
                assert!(!frame.has(flags::AFTER_GAP));
                assert_labels(&h, &[LABEL_EVOLVING]);
                assert!(has_text(&h, &format!("frames dropped {dropped}  gaps 1")), "the counters stay");
            }
        }
    }
    assert!(seen_gap);
    assert_eq!(h.state().ui.telemetry_gaps(), 1);
    // Audio stops: the last field stays, labelled.
    h.run_steps(STALE_FRAMES as usize + 2);
    assert_labels(&h, &[LABEL_HELD]);
}

#[test]
fn the_status_line_is_the_frames_own_numbers() {
    let patch = ParamValues::default().with(P::Feed, 0.03).with(P::Kill, 0.057).with(P::DiffusionU, 0.2).with(P::DiffusionRatio, 0.3);
    let mut h = harness(Fixture::with_values(&patch, true));
    let mut rig = Rig::new(&patch, 48_000.0);
    rig.run(&mut h, 40);
    rig.run_to_frame(&mut h);
    {
        let frame = h.state().ui.field_frame().unwrap();
        assert_eq!(frame.words(), rig.frame().words());
        // Default rate 180: 180 / (60 × 0.5) = 6 steps per tick.
        assert_eq!(frame.word(at::STEPS), 6);
        assert_eq!(frame.model_time(), rig.engine.field().model_time());
        assert_eq!(rig.engine.field().model_time(), rig.engine.field().steps() as f64 * 0.5);
    }
    assert!(has_label(&h, &format!("model time {:.1}", rig.engine.field().model_time())));
    assert!(has_label(&h, "F 0.0300  k 0.0570"));
    assert!(has_label(&h, "Du 0.200  Dv 0.060"), "Dv is Diffusion U × V:U, as the solver used it");
    assert!(has_label(&h, "rate 180 t/s (6 steps × 0.5 × 60)"));
    assert!(has_label(&h, &format!("tick {}", rig.engine.ticks())));
    assert!(has_label(&h, "seed 2026") && has_label(&h, "frames dropped 0  gaps 0"));
    // The control side shows what was asked for.
    assert!(has_label(&h, "Dv = Diffusion U × V:U = 0.0600"));
    // The highest rate: 16 steps a tick, 480 units a second.
    rig.param(P::Evolution, 480.0);
    rig.run(&mut h, 200);
    assert_eq!(h.state().ui.field_frame().unwrap().word(at::STEPS), 16);
    assert!(has_label(&h, "rate 480 t/s (16 steps × 0.5 × 60)"));
    // A rate between whole steps: the line shows the steps of the frame's own tick.
    rig.param(P::Evolution, 100.0);
    rig.run(&mut h, 200);
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..60 {
        rig.run_to_frame(&mut h);
        let steps = h.state().ui.field_frame().unwrap().word(at::STEPS);
        assert!(has_label(&h, &format!("rate {} t/s ({steps} steps × 0.5 × 60)", steps * 30)));
        seen.insert(steps);
    }
    assert_eq!(seen.into_iter().collect::<Vec<_>>(), vec![3, 4], "100 units a second is 3⅓ steps a tick: threes and fours");
}

#[test]
fn the_readout_views_show_what_the_frame_measured_for_each_engine() {
    let patch = ParamValues::default();
    let mut h = harness(Fixture::with_values(&patch, true));
    let port = h.state().port.clone();
    // Scan: before audio the sample rate is not known, and nothing pretends otherwise.
    h.get_by_role_and_label(Role::Image, "Scan target waveform");
    assert!(has_label(&h, SCAN_TARGET_NOTE));
    h.get_by_label("Spectrum readout").click();
    h.run();
    h.get_by_role_and_label(Role::Image, "Spectrum harmonic amplitudes");
    assert!(has_label(&h, &format!("{SPECTRUM_NOTE}; a note keeps the harmonics below 0.48 × the sample rate")));
    assert!(port.take_events().is_empty(), "choosing a view is not an edit");
    assert_eq!(value(&h, P::Mode), 0.0, "and does not change the engine");
    let mut rig = Rig::new(&patch, 96_000.0);
    rig.note_on(57, 1.0);
    rig.run(&mut h, 40);
    assert!(
        has_label(&h, &format!("{SPECTRUM_NOTE}; rows: the harmonics a note on A3, A5, A7 keeps at 96000 Hz")),
        "the mask is the note's, at the engine's rate"
    );
    {
        // The amplitudes on hand are the engine's measurement, and they are not all zero.
        let frame = h.state().ui.field_frame().unwrap();
        let measured = rig.engine.readouts().measured();
        for n in 1..=45 {
            assert_eq!(frame.shell(0, n), measured.amplitudes[0][n] as f32);
            assert_eq!(frame.shell(1, n), measured.amplitudes[1][n] as f32);
        }
        assert!(mor_editor::views::shell_peak(frame) > 0.01);
        assert!(mor_editor::views::scan_peak(frame) > 0.01, "the Scan target is a waveform");
    }
    h.get_by_label("Colony readout").click();
    h.run();
    h.get_by_role_and_label(Role::Image, "Colony tiles");
    assert!(has_label(&h, COLONY_NOTE));
    {
        let frame = h.state().ui.field_frame().unwrap();
        let tiles = rig.engine.readouts().target().tiles;
        let mut order: Vec<usize> = (0..16).collect();
        order.sort_by(|a, b| tiles[*b].total_cmp(&tiles[*a]).then(a.cmp(b)));
        assert_eq!(field_view::most_active(frame, 3), order[..3].to_vec(), "the marked tiles are the engine's most active");
        for i in 0..16 {
            assert_eq!(frame.tile(i), tiles[i] as f32);
        }
    }
    h.get_by_label("Scan readout").click();
    h.run();
    assert_eq!(h.state().ui.readout_tab(), Mode::Scan);
    // The view follows the engine selector when that changes, from the editor or from the host.
    h.get_by_label("Engine Colony").click();
    h.run();
    assert_eq!(h.state().ui.readout_tab(), Mode::Colony);
    port.host_sets(P::Mode, 1.0);
    h.run();
    assert_eq!(h.state().ui.readout_tab(), Mode::Spectrum);
    // And stays where the user puts it while the engine does not change.
    h.get_by_label("Scan readout").click();
    h.run_steps(5);
    assert_eq!(h.state().ui.readout_tab(), Mode::Scan);
    let readout = h.state().ui.readout_rect().unwrap();
    assert!(readout.width() >= 280.0 && readout.height() >= 96.0);
}

/// One performance, rendered with the telemetry in a given state.
fn performance(telemetry: Option<&Telemetry>, mut each_block: impl FnMut(&mut Engine)) -> (Vec<f32>, Vec<f32>) {
    let patch = FACTORY[0].values();
    let mut engine = Engine::new(PrepareSpec { sample_rate: 48_000.0, max_block: BLOCK }, &patch).unwrap();
    let mut events = EventBuffer::new();
    let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
    let (mut out_l, mut out_r) = (Vec::new(), Vec::new());
    for block in 0..600usize {
        events.clear();
        if block % 40 == 0 {
            let key = 40 + (block / 40 * 5) as u8;
            events.push(3, EventKind::NoteOn { origin: Origin::Midi, channel: 0, key, note_id: -1, velocity: 0.9 });
        }
        if block % 40 == 25 {
            let key = 40 + (block / 40 * 5) as u8;
            events.push(100, EventKind::NoteOff { origin: Origin::Midi, addr: NoteAddr::key(0, key) });
        }
        if block % 7 == 0 {
            events.push(17, EventKind::Param { id: P::Feed, plain: 0.02 + (block % 100) as f64 * 0.0004 });
            events.push(200, EventKind::Param { id: P::ScanX, plain: (block % 30) as f64 / 30.0 });
        }
        match block {
            150 => events.push(0, EventKind::Param { id: P::Mode, plain: 2.0 }),
            230 => events.push(9, EventKind::Param { id: P::Seed, plain: 31.0 }),
            300 => events.push(0, EventKind::Param { id: P::Mode, plain: 1.0 }),
            380 => events.push(0, EventKind::Param { id: P::Freeze, plain: 1.0 }),
            420 => events.push(0, EventKind::Param { id: P::Freeze, plain: 0.0 }),
            _ => {}
        }
        engine.process(&events, &mut l, &mut r);
        if let Some(t) = telemetry {
            t.publish(&mut engine);
        }
        each_block(&mut engine);
        out_l.extend_from_slice(&l);
        out_r.extend_from_slice(&r);
    }
    (out_l, out_r)
}

#[test]
fn the_audio_is_bit_identical_whatever_the_editor_does() {
    let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<u32>>();
    // No editor: telemetry off.
    let off = Telemetry::default();
    let reference = performance(Some(&off), |_| {});
    assert_eq!(off.dropped(), (0, 0));
    assert!(reference.0.iter().any(|v| *v != 0.0), "the performance is not silence");
    assert!(reference.0 != reference.1, "and it is stereo");
    // No telemetry object at all.
    let none = performance(None, |_| {});
    assert_eq!((bits(&none.0), bits(&none.1)), (bits(&reference.0), bits(&reference.1)));
    // A real editor, open, draining and drawing every block, with its meter taken every block.
    let mut h = harness(Fixture::with_values(&FACTORY[0].values(), true));
    let port = h.state().port.clone();
    let telemetry = port.telemetry.as_ref().unwrap();
    assert!(telemetry.is_enabled());
    let mut ticks = std::collections::BTreeSet::new();
    let open = performance(Some(telemetry), |engine| {
        port.meter.as_ref().unwrap().publish(&engine.take_meter());
        h.run_steps(1);
        if h.state().ui.field_source() == Source::Live {
            ticks.insert(h.state().ui.field_frame().unwrap().tick());
        }
    });
    assert!(ticks.len() > 80, "the editor really was showing the performance: {} different frames", ticks.len());
    assert!(h.state().ui.meter_live() && !h.state().ui.scope().is_empty());
    assert_eq!(telemetry.dropped(), (0, 0), "an editor that draws loses nothing");
    assert_eq!((bits(&open.0), bits(&open.1)), (bits(&reference.0), bits(&reference.1)), "an open editor changes no sample");
    // Telemetry on and nobody reading (a starved editor): the rings fill, records are dropped and counted.
    let stuck = Telemetry::default();
    stuck.set_enabled(true);
    let full = performance(Some(&stuck), |_| {});
    let (lost_frames, lost_scope) = stuck.dropped();
    assert!(lost_frames > 0 && lost_scope > 0, "the rings did fill: {lost_frames} {lost_scope}");
    assert_eq!((bits(&full.0), bits(&full.1)), (bits(&reference.0), bits(&reference.1)), "telemetry pressure changes no sample");
    // An editor that opens and closes in the middle.
    let toggled = Telemetry::default();
    let mut block = 0;
    let closing = performance(Some(&toggled), |_| {
        block += 1;
        match block {
            100 => toggled.set_enabled(true),
            300 => toggled.set_enabled(false),
            _ => {}
        }
        if block % 3 == 0 {
            let mut frame = FieldFrame::new();
            while toggled.take_frame(&mut frame) {}
            toggled.drain_scope(|_, _| {});
        }
    });
    assert_eq!((bits(&closing.0), bits(&closing.1)), (bits(&reference.0), bits(&reference.1)), "opening and closing changes no sample");
}

#[test]
fn meters_and_scope_show_real_engine_output_or_say_there_is_none() {
    let mut h = harness(Fixture::new(true));
    // No audio has run yet: the editor says so instead of guessing.
    h.get_by_label("Meters: audio not running");
    h.get_by_label("Scope: audio not running");
    assert!(!h.state().ui.meter_live() && h.state().ui.scope_rect().is_none() && h.state().ui.scope().is_empty());

    // Drive a real engine hard enough to reach the ceiling: eight loud voices of pure anchor in unison.
    let patch = values(&h).with(P::OutputDb, 6.0).with(P::Velocity, 0.0).with(P::Anchor, 1.0).with(P::Sustain, 1.0).with(P::Width, 0.0);
    h.state().port.host_restores(&patch);
    let port = h.state().port.clone();
    let mut rig = Rig::new(&patch, 96_000.0);
    for _ in 0..8 {
        rig.note_on(57, 1.0);
    }
    let mut m = Meter::default();
    let mut all: Vec<[f32; 2]> = Vec::new();
    for _ in 0..80 {
        m = rig.block(&port);
        all.extend(rig.l.iter().zip(rig.r.iter()).map(|(l, r)| [*l, *r]));
        h.run_steps(1);
    }
    assert!(h.state().ui.meter_live());
    assert!(m.pre_peak > 0.85 && m.voices == 8 && m.protection > 0, "the fixture really drives the ceiling: {m:?}");
    assert!(has_label(&h, "Voices 8/8") && has_label(&h, "Fades 0/16"));
    assert!(has_text(&h, "Ceiling active"), "the protection indicator reflects the real pre-ceiling level");
    assert!(has_label(&h, &format!("Protection {}", m.protection)), "the protection count is the engine's");
    assert!(has_label(&h, "solver 0") && has_label(&h, "readout 0") && has_label(&h, "voice 0") && has_label(&h, "output 0"));
    assert!(has_label(&h, "Edits rejected 0") && has_label(&h, "Notes injected 8"));
    assert!(h.query_by_label("Meters: audio not running").is_none());
    // The scope is the newest output, sample for sample.
    let scope = h.state().ui.scope();
    assert_eq!(scope.len(), field_view::SCOPE_FRAMES);
    assert_eq!(scope, &all[all.len() - scope.len()..], "exactly what the engine wrote to the host");
    assert!(h.state().ui.scope_rect().is_some());
    assert!(has_text(&h, "Scope: the output, newest 1024 frames, ±1 of full scale"));

    // The audio thread stops publishing: after a while the editor says so.
    h.run_steps(60);
    assert!(!h.state().ui.meter_live());
    h.get_by_label("Meters: audio not running");
    assert!(h.state().ui.scope().is_empty());
    assert!(!has_label(&h, "Voices 8/8"), "a stale reading is not shown as current");
    assert!(has_label(&h, "Sounding now: audio not running"));

    // An instance without a telemetry path says that, and shows no meter and no live picture.
    let h2 = harness(Fixture::new(false));
    h2.get_by_label("Meters unavailable in this host");
    assert!(h2.query_by_label_contains("Voices").is_none());
    assert!(has_label(&h2, LABEL_PREVIEW));
}

#[test]
fn diagnostics_from_the_engine_are_shown_not_hidden() {
    let mut h = harness(Fixture::new(true));
    let mut engine = Engine::new(PrepareSpec { sample_rate: 48_000.0, max_block: 64 }, &ParamValues::default()).unwrap();
    let mut events = EventBuffer::new();
    for key in 0..20u8 {
        events.push(0, EventKind::NoteOn { origin: Origin::Midi, channel: 0, key: 40 + key, note_id: -1, velocity: 1.0 });
    }
    events.push_checked(0, EventKind::note_on(99, 60, -1, 1.0)); // malformed
    let (mut l, mut r) = (vec![0.0f32; 64], vec![0.0f32; 64]);
    engine.process(&events, &mut l, &mut r);
    h.state().port.meter.as_ref().unwrap().publish(&engine.take_meter());
    h.run();
    assert!(has_text(&h, "12 voice(s) stolen"));
    assert!(has_text(&h, "1 malformed event(s) ignored"));
    assert!(has_label(&h, "Notes injected 20"), "a stolen voice's note still injected");
    // Every counter of the engine has a line. These cannot be raised by an
    // admitted performance, so the reading is written by hand here; the path
    // from the meter to the screen is the real one.
    let all = Meter {
        output_faults: 2,
        rejected_calls: 3,
        ledger_overflows: 4,
        note_ends_dropped: 5,
        residual_evictions: 6,
        readout_faults: 7,
        voice_faults: 8,
        flush_ignored: 9,
        solver_faults: 10,
        residuals: 11,
        ..Meter::default()
    };
    h.state().port.meter.as_ref().unwrap().publish(&all);
    h.run();
    for line in [
        "3 block(s) with malformed or too many events",
        "4 note overflow(s)",
        "5 note end(s) were not collected",
        "6 fade(s) cut short",
        "9 note or pedal event(s) arrived outside a processing block",
    ] {
        assert!(has_text(&h, line), "missing: {line}");
    }
    for counter in ["output 2", "readout 7", "voice 8", "solver 10", "Fades 11/16"] {
        assert!(has_label(&h, counter), "missing: {counter}");
    }
    // And the reports of editor edits a host kept refusing (a port that counts them).
    struct Refusing(LoopbackPort);
    impl HostPort for Refusing {
        fn param(&self, id: P) -> f64 {
            self.0.param(id)
        }
        fn begin(&self, id: P) -> bool {
            self.0.begin(id)
        }
        fn set(&self, id: P, plain: f64) {
            self.0.set(id, plain)
        }
        fn end(&self, id: P) {
            self.0.end(id)
        }
        fn meter(&self) -> Option<Option<(Meter, u32)>> {
            self.0.meter()
        }
        fn restore_generation(&self) -> u32 {
            self.0.restore_generation()
        }
        fn rejected_edits(&self) -> u64 {
            self.0.rejected_edits()
        }
        fn refused_reports(&self) -> u64 {
            7
        }
    }
    let port = Refusing(LoopbackPort::new(&ParamValues::default(), true));
    let mut ui = EditorUi::new();
    ui.preset_dir = None;
    let mut h = Harness::builder().with_size(egui::vec2(1100.0, 700.0)).build_ui_state(|ui, ed: &mut EditorUi| ed.draw(ui, &port), ui);
    h.run();
    assert!(h.query_all_by_label_contains("7 gesture report(s) dropped").next().is_some(), "the refused reports are shown");
}

#[test]
fn a_reopened_editor_shows_no_meter_until_it_has_a_complete_reading() {
    // The meter outlives the editor window. An editor opened later, whose
    // first reading finds the audio thread in the middle of a publish, must
    // not show an empty set of numbers as live data.
    let h = harness(Fixture::new(true));
    let port = h.state().port.clone();
    let m = Meter { voices: 5, scan_voices: 5, sample_rate: 48_000.0, ..Meter::default() };
    for _ in 0..3 {
        port.meter.as_ref().unwrap().publish(&m);
    }
    drop(h);
    port.meter_busy.store(true, Ordering::Relaxed);
    let mut ui = EditorUi::new();
    ui.preset_dir = None;
    let mut h = harness(Fixture { ui, port: port.clone() });
    h.run_steps(3);
    assert!(!h.state().ui.meter_live(), "no complete reading yet");
    h.get_by_label("Meters: audio not running");
    assert!(!has_label(&h, "Voices 0/8"));
    // Once a complete reading arrives, it is shown.
    port.meter_busy.store(false, Ordering::Relaxed);
    port.meter.as_ref().unwrap().publish(&m);
    h.run_steps(1);
    assert!(h.state().ui.meter_live());
    assert!(has_label(&h, "Voices 5/8"));
}

#[test]
fn a_steady_level_is_shown_as_itself_and_the_ceiling_indicator_follows_the_knee() {
    let mut h = harness(Fixture::new(true));
    let steady = Meter { peak_l: 0.5, peak_r: 0.25, pre_peak: 0.90, voices: 3, sample_rate: 48_000.0, ..Meter::default() };
    for _ in 0..12 {
        h.state().port.meter.as_ref().unwrap().publish(&steady);
        h.run_steps(1);
    }
    assert!(has_text(&h, "L  -6.0 dB"), "0.5 of full scale is -6.0 dB");
    assert!(has_text(&h, "R -12.0 dB"), "0.25 of full scale is -12.0 dB");
    assert!(has_text(&h, "Ceiling active"), "0.90 is above the knee");
    assert!(has_label(&h, "Pre-ceiling peak -0.9 dB"));
    // Just below the knee it is idle.
    let below = Meter { pre_peak: 0.84, ..steady };
    for _ in 0..80 {
        h.state().port.meter.as_ref().unwrap().publish(&below);
        h.run_steps(1);
    }
    assert!(has_text(&h, "Ceiling idle"));
}

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("mor-editor-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

#[test]
fn presets_save_load_and_never_overwrite_silently() {
    let dir = temp_dir("presets");
    let mut fx = Fixture::new(true);
    fx.ui.preset_dir = Some(dir.clone());
    let mut h = tall(fx);
    h.get_by_label("Save / Load").click();
    h.run();
    h.get_by_label("No saved presets yet");
    assert!(has_text(&h, "the recipe (the patch), not the grown field"), "what a preset holds is said where presets are saved");

    // Shape a sound, name it, save it.
    h.get_by_label("Engine Colony").click();
    h.run();
    type_value(&mut h, "Evolution Rate", "300");
    let saved = values(&h);
    h.get_by_role_and_label(Role::TextInput, "Save as").click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Save as").type_text("Bright Thing");
    h.run();
    h.get_by_label("Save").click();
    h.run();
    let file = dir.join("Bright Thing.morphogenesispreset");
    assert!(file.is_file(), "the preset file was written");
    assert_eq!(
        Preset::from_bytes(&std::fs::read(&file).unwrap()).unwrap(),
        Preset { name: "Bright Thing".into(), description: String::new(), params: saved }
    );
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no temporary file is left behind");

    // Change the sound; saving under the same name asks first and changes nothing.
    h.get_by_label("Engine Spectrum").click();
    h.run();
    h.get_by_label("Save").click();
    h.run();
    assert!(has_text(&h, "already exists"));
    assert_eq!(Preset::from_bytes(&std::fs::read(&file).unwrap()).unwrap().params, saved, "the existing preset is untouched");
    // The listed preset loads back: the engine returns to Colony, through gestures.
    h.state().port.take_events();
    h.get_by_label("Load Bright Thing").click();
    h.run();
    assert_eq!(values(&h), saved);
    assert_eq!(h.state().port.take_events(), gesture(P::Mode, 2.0));
    // Saving again asks again; the explicit second click overwrites.
    h.get_by_label("Engine Scan").click();
    h.run();
    h.get_by_label("Save").click();
    h.run();
    assert!(has_text(&h, "already exists"));
    h.get_by_label("Overwrite").click();
    h.run();
    assert_eq!(Preset::from_bytes(&std::fs::read(&file).unwrap()).unwrap().params.get(P::Mode), 0.0);

    // Loading a file by path; a broken file changes nothing and says why.
    let bad = dir.join("broken.morphogenesispreset");
    std::fs::write(&bad, b"{ not a preset").unwrap();
    // So does a state document under a preset's name, and a preset with a value out of range.
    let state = dir.join("state.morphogenesispreset");
    std::fs::write(&state, mor_core::state::PluginState::default().to_bytes()).unwrap();
    let out_of_range = dir.join("range.morphogenesispreset");
    let text = String::from_utf8(Preset { name: "X".into(), description: String::new(), params: saved }.to_bytes()).unwrap();
    let broken = text.replace("300.0", "3000.0");
    assert_ne!(broken, text, "the fixture really changes the document");
    std::fs::write(&out_of_range, broken).unwrap();
    for file in [&bad, &state, &out_of_range] {
        let before = values(&h);
        h.state_mut().ui.status.clear();
        let field = h.get_by_role_and_label(Role::TextInput, "Load file");
        field.click();
        h.run();
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run();
        h.get_by_role_and_label(Role::TextInput, "Load file").type_text(file.to_str().unwrap());
        h.run();
        h.state().port.take_events();
        h.get_by_label("Load").click();
        h.run();
        assert_eq!(values(&h), before, "{}: a rejected file leaves the patch alone", file.display());
        assert!(h.state().port.take_events().is_empty());
        assert!(h.state().ui.status.contains(file.file_name().unwrap().to_str().unwrap()), "status: {}", h.state().ui.status);
        assert!(!h.state().ui.status.contains("Loaded"), "status: {}", h.state().ui.status);
    }
    // An empty name is refused before anything is written.
    let mut fx = Fixture::new(true);
    fx.ui.preset_dir = Some(dir.clone());
    let mut h = tall(fx);
    h.get_by_label("Save / Load").click();
    h.run();
    h.get_by_label("Save").click();
    h.run();
    assert!(has_text(&h, "give the preset a name"));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 4);
    std::fs::remove_dir_all(&dir).unwrap();
}

// ---------------------------------------------------------------------------
// Fixes ported from Attractor's editor (the commits are named at each test).
// ---------------------------------------------------------------------------

/// The step of a control's value text at `v`: the smallest change a person can see or type.
fn text_step(d: &mor_core::params::ParamDesc, v: f64) -> f64 {
    if d.is_stepped() {
        1.0
    } else if d.unit == Unit::Milliseconds && v >= 1000.0 {
        10.0 // shown as seconds with two digits
    } else {
        10f64.powi(-(d.decimals as i32))
    }
}

/// Attractor 9a332ca. VST3 carries values in normalized form, and the round
/// trip changes the last bits of the logarithmic parameters. The preset is
/// still that preset; a change a person can make is not.
#[test]
fn a_factory_preset_is_recognised_after_the_normalized_round_trip_and_nothing_else_is() {
    let round_trip = |exact: &ParamValues, single: bool| {
        let mut out = *exact;
        for d in DESCRIPTORS.iter() {
            let n = d.to_normalized(exact.get(d.id));
            out.set(d.id, d.sanitize_normalized(if single { n as f32 as f64 } else { n }).unwrap());
        }
        out
    };
    for (i, preset) in FACTORY.iter().enumerate() {
        let exact = preset.values();
        for (what, v) in [("exact", exact), ("double", round_trip(&exact, false)), ("single", round_trip(&exact, true))] {
            assert_eq!(matching_factory(&v), Some(i), "{} ({what})", preset.name);
        }
        // One step of what the value text shows, or of a whole-number parameter, is another patch.
        for d in DESCRIPTORS.iter() {
            let v = exact.get(d.id);
            let step = text_step(d, v);
            let moved = exact.with(d.id, if v + step <= d.max { v + step } else { v - step });
            assert_ne!(moved, exact, "{}", d.key);
            assert_eq!(matching_factory(&moved), None, "{} with another {}", preset.name, d.key);
        }
    }
    // The round trip really is inexact for the logarithmic parameters (the
    // three times and Resonance Decay), whatever the factory list holds: on
    // patches spread over the ranges the bits change, and it is still the
    // same patch, while a visible step never is.
    let mut inexact = std::collections::BTreeSet::new();
    for k in 1..200 {
        let exact = ParamValues(std::array::from_fn(|i| {
            let d = &DESCRIPTORS[i];
            d.sanitize_plain(d.to_plain((k as f64 * 0.618_033_988_75 + i as f64 * 0.137).fract())).unwrap()
        }));
        for single in [false, true] {
            let back = round_trip(&exact, single);
            for d in DESCRIPTORS.iter() {
                if back.get(d.id) != exact.get(d.id) {
                    assert!(!d.is_stepped(), "{}: a whole number survives the round trip", d.key);
                    if !single {
                        inexact.insert(d.id);
                    }
                }
            }
            assert!(same_patch(&exact, &back), "patch {k} (single precision: {single})");
        }
        for d in DESCRIPTORS.iter() {
            let v = exact.get(d.id);
            let step = text_step(d, v);
            let moved = exact.with(d.id, if v + step <= d.max { v + step } else { v - step });
            assert!(!same_patch(&exact, &moved), "patch {k}: {} moved by one step of its text is another patch", d.key);
        }
    }
    for id in [P::ColonyDecay, P::Attack, P::Decay, P::Release] {
        assert!(inexact.contains(&id), "{id:?}: the round trip is exact now, so this test shows nothing for it ({inexact:?})");
    }
    // The picker shows the name of a preset that came back through the round trip.
    for preset in FACTORY.iter() {
        let h = harness(Fixture::with_values(&round_trip(&preset.values(), true), true));
        h.get_by_role_and_label(Role::ComboBox, &format!("Preset: {}", preset.name));
    }
}

/// Attractor eba8936. "Overwrite" is the answer to a question about one
/// sound. Whatever replaces that sound as a whole withdraws the question;
/// turning a knob does not.
#[test]
fn a_pending_overwrite_question_does_not_outlive_the_sound_it_was_about() {
    let dir = temp_dir("overwrite-question");
    let mut fx = Fixture::with_values(&ParamValues::default().with(P::Seed, 5.0), true);
    fx.ui.preset_dir = Some(dir.clone());
    let mut h = tall(fx);
    h.get_by_label("Save / Load").click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Save as").click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Save as").type_text("Mine");
    h.run();
    h.get_by_label("Save").click();
    h.run();
    let file = dir.join("Mine.morphogenesispreset");
    let original = std::fs::read(&file).unwrap();
    let ask = |h: &mut Harness<'_, Fixture>| {
        h.get_by_label("Save").click();
        h.run();
        h.get_by_label("Overwrite");
    };
    type Replace = fn(&mut Harness<'_, Fixture>);
    let replacements: [(&str, Replace); 5] = [
        ("the preset picker", |h| choose_preset(h, FACTORY[0].name)),
        ("the next button", |h| h.get_by_label(">").click()),
        ("the previous button", |h| h.get_by_label("<").click()),
        ("a preset file", |h| h.get_by_label("Load Mine").click()),
        ("a state restored by the host", |h| h.state().port.host_restores(&ParamValues::default().with(P::Seed, 99.0))),
    ];
    for (what, replace) in replacements {
        // The patch is its own again before each question.
        h.state().port.host_sets(P::Seed, 5.0);
        h.run();
        ask(&mut h);
        replace(&mut h);
        h.run();
        assert!(h.query_by_label("Overwrite").is_none(), "{what} replaced the sound: the question is withdrawn");
        assert_eq!(std::fs::read(&file).unwrap(), original, "{what}: nothing was written");
    }
    // The next press asks again and still writes nothing.
    ask(&mut h);
    assert_eq!(std::fs::read(&file).unwrap(), original);
    // An edit of the same sound leaves the question open, and the answer saves what is heard.
    type_value(&mut h, "Evolution Rate", "300");
    h.get_by_label("Overwrite").click();
    h.run();
    assert_eq!(Preset::from_bytes(&std::fs::read(&file).unwrap()).unwrap().params, values(&h));
    assert_eq!(values(&h).get(P::Evolution), 300.0);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Attractor e3cc681. The arrows go to the neighbour of the preset that was
/// loaded or recognised last, also when a control was changed since:
/// reloading the same preset left the player with the sound they were
/// moving away from. (`ui::neighbour` is checked for lists of any length in
/// the crate's unit tests; this is the editor on the factory list as it is.)
#[test]
fn the_arrows_step_to_the_neighbour_also_after_an_edit() {
    // The menu is the eighteen factory presets and then the ten worlds (ADR 0009): the arrows go through all.
    let n = MENU_COUNT;
    let at = |i: usize| menu(i).expect("a preset of the menu");
    assert_eq!((n, at(0).name, at(FACTORY.len()).world(), at(n - 1).world()), (28, FACTORY[0].name, 1, 10));
    for i in 0..n {
        for (arrow, to) in [(">", (i + 1) % n), ("<", (i + n - 1) % n)] {
            let mut h = harness(Fixture::with_values(&at(i).values(), true));
            h.get_by_role_and_label(Role::ComboBox, &format!("Preset: {}", at(i).name));
            let (from, to_point) = slider_points(&h, "Stereo Width", 0.2, 0.83);
            drag(&mut h, from, to_point);
            h.get_by_role_and_label(Role::ComboBox, "Preset: Custom patch");
            h.get_by_label(arrow).click();
            h.run();
            assert_eq!(values(&h), at(to).values(), "{arrow} from an edited {}", at(i).name);
            h.get_by_role_and_label(Role::ComboBox, &format!("Preset: {}", at(to).name));
        }
    }
    // Automation from the host is an edit like any other.
    let mut h = harness(Fixture::with_values(&at(n - 1).values(), true));
    h.state().port.host_sets(P::Evolution, 33.0);
    h.run();
    h.get_by_label(">").click();
    h.run();
    assert_eq!(values(&h), FACTORY[0].values(), "next from the last (edited) preset wraps to the first");
    // An editor opened on a patch that is no preset starts at the ends of the list.
    let custom = FACTORY[FACTORY.len() / 2].values().with(P::Evolution, 33.0);
    for (arrow, to) in [(">", 0), ("<", n - 1)] {
        let mut h = harness(Fixture::with_values(&custom, true));
        h.get_by_label(arrow).click();
        h.run();
        assert_eq!(values(&h), at(to).values(), "{arrow} from a patch that is no preset");
        assert!(has_text(&h, &format!("Loaded {}", at(to).name)));
    }
}

/// Presses near the left end of `rect`, moves to the right end and releases there.
fn moving_click(h: &mut Harness<'_, Fixture>, rect: egui::Rect) {
    let (from, to) = (rect.left_center() + egui::vec2(2.0, 0.0), rect.right_center() - egui::vec2(2.0, 0.0));
    assert!(from.distance(to) > 10.0, "further than the toolkit lets a click move: {rect:?}");
    drag(h, from, to);
}

/// Attractor e3cc681. A button acts when it is pressed and released on it,
/// however far the pointer moved on the button and however long the press
/// was. Released anywhere else, it does nothing. Reseed counts the presses:
/// each one is exactly one step of the seed.
#[test]
fn a_button_pressed_with_a_moving_or_resting_pointer_still_acts() {
    let mut h = tall(Fixture::with_values(&ParamValues::default().with(P::Seed, 100.0), true));
    let port = h.state().port.clone();
    let reseed = h.state().ui.reseed_rect().unwrap();
    moving_click(&mut h, reseed);
    assert_eq!(value(&h, P::Seed), 101.0, "a moving click, once");
    moving_click(&mut h, reseed);
    moving_click(&mut h, reseed);
    assert_eq!(value(&h, P::Seed), 103.0, "once per press");
    // Held for more than a second (50 ms per frame).
    press(&mut h, reseed.center());
    h.run_steps(30);
    assert_eq!(value(&h, P::Seed), 103.0, "nothing happens before the release");
    release(&mut h, reseed.center());
    assert_eq!(value(&h, P::Seed), 104.0, "a long press");

    // The movement and the release arrive in one frame, as they do from a real window; then the press too.
    let (left, right) = (reseed.left_center() + egui::vec2(2.0, 0.0), reseed.right_center() - egui::vec2(2.0, 0.0));
    press(&mut h, left);
    h.event(egui::Event::PointerMoved(right));
    h.event(button_event(right, false));
    h.run();
    assert_eq!(value(&h, P::Seed), 105.0, "moved and released in one frame");
    h.event(egui::Event::PointerMoved(left));
    h.run();
    h.event(button_event(left, true));
    h.event(egui::Event::PointerMoved(right));
    h.event(button_event(right, false));
    h.run();
    assert_eq!(value(&h, P::Seed), 106.0, "pressed, moved and released in one frame");
    // The other mouse buttons do nothing.
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: right,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.run_steps(30);
    }
    assert_eq!(value(&h, P::Seed), 106.0, "the secondary button");
    let events = port.take_events();
    assert!(well_formed(&events) && begins(&events) == 6 && sets(&events) == vec![P::Seed], "six presses, six whole gestures: {events:?}");

    // Taken back: released off the button. And a drag that began elsewhere does not press it.
    let outside = reseed.center() + egui::vec2(0.0, 200.0);
    drag(&mut h, reseed.center(), outside);
    press(&mut h, reseed.center());
    h.event(egui::Event::PointerMoved(outside));
    h.event(button_event(outside, false));
    h.run();
    h.remove_cursor();
    h.run();
    assert!(port.take_events().is_empty(), "released off the button: nothing");
    let (slider, _) = slider_points(&h, "Velocity", 0.5, 0.5);
    drag(&mut h, slider, reseed.center());
    assert!(sets(&port.take_events()).iter().all(|id| *id == P::Velocity), "a drag that ends on the button is not a press of it");
    assert_eq!(value(&h, P::Seed), 106.0);

    // The other buttons follow the same rule.
    let colony = h.state().ui.mode_button_rect(Mode::Colony).unwrap();
    moving_click(&mut h, colony);
    assert_eq!(value(&h, P::Mode), 2.0);
    let eight = h.state().ui.path_button_rect(ScanPath::FigureEight).unwrap();
    moving_click(&mut h, eight);
    assert_eq!(value(&h, P::ScanPath), 1.0);
    let freeze = h.state().ui.control_rect(P::Freeze).unwrap();
    moving_click(&mut h, freeze);
    assert_eq!(value(&h, P::Freeze), 1.0);
    let panic = h.state().ui.panic_rect().unwrap();
    moving_click(&mut h, panic);
    assert_eq!(port.panics.load(Ordering::Acquire), 1);
    let layer = h.get_by_label("Field layer Blend q").rect();
    moving_click(&mut h, layer);
    assert_eq!(h.state().ui.field_layer(), Layer::Blend);
    let tab = h.get_by_label("Spectrum readout").rect();
    moving_click(&mut h, tab);
    assert_eq!(h.state().ui.readout_tab(), Mode::Spectrum);
    let next = h.get_by_label(">").rect();
    moving_click(&mut h, next);
    assert_eq!(values(&h), FACTORY[0].values(), "the arrow, from a patch that is no preset");
    let library = h.get_by_label("Save / Load").rect();
    moving_click(&mut h, library);
    h.get_by_label("No saved presets yet");
    let field = value_field_rect(&h, "Velocity");
    moving_click(&mut h, field);
    assert!(h.get_by_role_and_label(Role::TextInput, "Velocity").is_focused());
    h.key_press(egui::Key::Escape);
    h.run();
    // The picker opens, takes a choice and closes.
    port.host_sets(P::Evolution, 33.0);
    h.run();
    h.get_by_role_and_label(Role::ComboBox, "Preset: Custom patch");
    let picker = h.get_by_role(Role::ComboBox).rect();
    moving_click(&mut h, picker);
    let heading = format!("{} presets", FACTORY[0].mode().name());
    assert!(has_label(&h, &heading), "the list opened");
    let item = h.get_by_label(FACTORY[0].name).rect();
    moving_click(&mut h, item);
    h.get_by_role_and_label(Role::ComboBox, &format!("Preset: {}", FACTORY[0].name));
    assert!(!has_label(&h, &heading), "the list closed");
    assert!(well_formed(&port.take_events()));
}

/// ADR 0009. A World preset is chosen from the menu like any other and the
/// World control is one gesture on the World parameter; while a world plays,
/// the picture is the audio thread's medium, cell for cell, with the cells
/// that do not conduct in their own grey, and it says so.
#[test]
fn a_world_is_chosen_in_the_editor_and_the_picture_is_its_medium() {
    use mor_core::presets::WORLD;
    let rooms = &WORLD[0];
    let mut h = harness(Fixture::new(true));
    let port = h.state().port.clone();
    choose_preset(&mut h, rooms.name);
    assert_eq!(values(&h), rooms.values(), "the preset arrived whole");
    assert!(well_formed(&port.take_events()));
    h.get_by_role_and_label(Role::ComboBox, &format!("Preset: {}", rooms.name));
    assert!(has_label(&h, "World: Struck Rooms") && has_label(&h, WORLD_NOTE));
    // The control: one key press is one world, as one complete gesture; the last step is Off.
    h.get_by_role_and_label(Role::Slider, "World").focus();
    h.run();
    h.key_press(egui::Key::ArrowRight);
    h.run();
    assert_eq!(port.take_events(), gesture(P::World, 2.0));
    // The World presets differ in their world only, so the control walks them.
    assert!(has_label(&h, "World: Ring Harp"));
    h.get_by_role_and_label(Role::ComboBox, "Preset: Ring Harp");
    for _ in 0..2 {
        h.key_press(egui::Key::ArrowLeft);
        h.run();
    }
    assert_eq!(values(&h).world(), 0);
    assert!(has_label(&h, "Next note: Scan") && !has_label(&h, "World medium"));
    port.take_events();

    // A real engine with the preset, publishing as an adapter does. Whatever frame is on screen, the picture
    // is the engine's medium cell for cell: palette for how far a cell is raised, grey where it does not conduct.
    let mut h = harness(Fixture::with_values(&rooms.values(), true));
    let mut rig = Rig::new(&rooms.values(), 48_000.0);
    let picture_is_the_medium = |h: &Harness<'_, Fixture>, rig: &Rig| -> (usize, usize) {
        let ui = &h.state().ui;
        let shown = ui.field_frame().unwrap();
        assert_eq!(shown.words(), rig.frame().words(), "the frame on screen is the engine's");
        assert!(shown.has(flags::WORLD));
        let world = rig.engine.world();
        let (mut walls, mut raised) = (0, 0);
        for y in 0..N {
            for x in 0..N {
                let want = if world.is_open(x, y) { palette(world.raised(x, y)) } else { WALL };
                assert_eq!(ui.field_pixels()[pixel_index(x, y)], want, "cell ({x}, {y})");
                walls += usize::from(!world.is_open(x, y));
                raised += usize::from(world.is_open(x, y) && world.raised(x, y) > 0.5);
            }
        }
        (walls, raised)
    };
    // Struck Rooms has walls.
    rig.run_to_frame(&mut h);
    let (walls, _) = picture_is_the_medium(&h, &rig);
    assert!(walls > 100, "{walls} cells of the rooms' walls are in the picture");
    assert!(palette_position(WALL).is_none(), "a wall cannot be taken for a value");
    assert!(has_label(&h, "World medium") && has_label(&h, LABEL_WORLD) && !has_label(&h, "Field layer U"));
    // Footsteps has pacemakers that fire by themselves: within a few seconds a frame shows a ring of raised cells.
    rig.param(P::World, 10.0);
    h.state().port.host_sets(P::World, 10.0);
    let mut most = 0;
    for _ in 0..200 {
        rig.run_to_frame(&mut h);
        let (walls, raised) = picture_is_the_medium(&h, &rig);
        assert_eq!(walls, 0, "Footsteps has no walls");
        most = most.max(raised);
        if most > 10 {
            break;
        }
    }
    assert!(most > 10, "at most {most} raised cells were in a picture of a medium with pacemakers");
    // The engine is not asked what a world is: World off in the engine, and the next frame is the field again.
    rig.param(P::World, 0.0);
    h.state().port.host_sets(P::World, 0.0);
    rig.run_to_frame(&mut h);
    rig.run_to_frame(&mut h);
    let ui = &h.state().ui;
    assert!(!ui.field_frame().unwrap().has(flags::WORLD));
    assert_picture_is(ui, &rig.frame(), Layer::V);
    assert!(!has_label(&h, LABEL_WORLD) && has_label(&h, "Shared field"));
}
