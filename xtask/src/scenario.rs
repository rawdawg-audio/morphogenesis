//! The deterministic performances `render` and `listen` play: explicit
//! event timelines, no MIDI files, no randomness. The renderer drives the
//! production [`Engine`] and photographs its field on the way.

use crate::Res;
use mor_core::analysis::{Stereo, Timeline};
use mor_core::engine::{Engine, Meter, PrepareSpec};
use mor_core::field::{CELLS, N};
use mor_core::midi::{EventBuffer, EventKind, NoteAddr, Origin};
use mor_core::params::{ParamId as P, ParamValues};
use mor_core::readout::colony::tile_activities;
use mor_core::readout::q_of;

/// A named performance.
#[derive(Clone)]
pub struct Scenario {
    pub name: String,
    /// What is played, for the manifest.
    pub description: String,
    pub timeline: Timeline,
    /// State loads: at this frame (a call boundary) the whole patch is
    /// restored, as a host does when it loads a state while notes sound.
    pub loads: Vec<(u64, ParamValues)>,
    /// Frames after which every key and pedal is up.
    pub released_at: u64,
    /// Nominal length in frames (rendering may go on for the release).
    pub frames: u64,
}

pub const NAMES: [&str; 20] = [
    "note", "low", "mid", "high", "tour", "chord", "repeat", "sustain", "drone", "regions", "bend", "pedal", "velocity", "octaves",
    "steal", "hits", "sparse", "long", "key<N>", "silence",
];

/// What `--release-seconds` is when it is not given: the longest release
/// the instrument has (Release 20 s), so a file ends in silence.
pub const DEFAULT_RELEASE_SECONDS: f64 = 20.5;
pub const MAX_RELEASE_SECONDS: f64 = 30.0;
/// Longest nominal length of a render.
pub const MAX_SECONDS: f64 = 600.0;

fn on(t: &mut Timeline, at: u64, channel: u8, key: u8, velocity: f32) {
    t.at(at, EventKind::NoteOn { origin: Origin::Midi, channel, key, note_id: -1, velocity });
}

/// Builds the fixture `name` for `seconds` at `rate`. Keys and pedals are
/// all up at 60 % of the duration (80 % for `sustain`, 90 % for `drone`), so
/// the rest of the nominal length is release.
pub fn build(name: &str, rate: f64, seconds: f64) -> Res<Scenario> {
    if !(seconds.is_finite() && (0.1..=MAX_SECONDS).contains(&seconds)) {
        return Err(format!("--seconds must be between 0.1 and {MAX_SECONDS}").into());
    }
    if (PrepareSpec { sample_rate: rate, max_block: 1 }).validate().is_err() {
        return Err("--rate must be a whole number of hertz from 32000 to 192000".into());
    }
    let s = |t: f64| (t * rate).round() as u64;
    let frames = s(seconds);
    let mut hold = s(seconds * 0.6);
    let mut t = Timeline::new();
    let single = |t: &mut Timeline, key: u8, hold: u64| {
        t.note(0, hold, 0, key, 0.8);
        format!("key {key} at velocity 0.8, held for 60 % of the duration")
    };
    let description = match name {
        "note" => format!("A3: {}", single(&mut t, 57, hold)),
        "low" => format!("C2: {}", single(&mut t, 36, hold)),
        "mid" => format!("A4: {}", single(&mut t, 69, hold)),
        "high" => format!("C6: {}", single(&mut t, 84, hold)),
        "tour" => {
            let step = hold / 4;
            for (i, key) in [36u8, 57, 69, 84].iter().enumerate() {
                t.note(i as u64 * step, step * 8 / 10, 0, *key, 0.8);
            }
            "C2, A3, A4, C6 (keys 36 57 69 84) one after another at velocity 0.8: a low, two middle and a high note".to_owned()
        }
        "chord" => {
            for (i, key) in [45u8, 52, 57, 60, 64].iter().enumerate() {
                let start = s(0.03 * i as f64);
                t.note(start, hold - start, 0, *key, 0.8);
            }
            "A minor seventh spread A2 E3 A3 C4 E4 (keys 45 52 57 60 64), strummed 30 ms apart at velocity 0.8, held for 60 % of the duration"
                .to_owned()
        }
        "repeat" => {
            let step = hold / 8;
            for i in 0..8u64 {
                t.note(i * step, step * 8 / 10, 0, 57, 0.8);
            }
            "A3 (key 57) eight times at velocity 0.8: every strike injects at the same place of the field, so each one meets what the earlier ones left".to_owned()
        }
        "sustain" => {
            hold = s(seconds * 0.8);
            t.note(0, hold, 0, 57, 0.8);
            "A3 (key 57) at velocity 0.8, held for 80 % of the duration, then released".to_owned()
        }
        "drone" => {
            hold = s(seconds * 0.9);
            t.note(0, hold, 0, 45, 0.7);
            t.note(0, hold, 0, 52, 0.7);
            "A2 and E3 (keys 45 52) at velocity 0.7, held for 90 % of the duration".to_owned()
        }
        "regions" => {
            // Keys 38 and 91 inject near cells (13, 20) and (40, 44): two separate regions.
            let step = hold / 10;
            for i in 0..3u64 {
                t.note(2 * i * step, step * 6 / 10, 0, 38, 0.9);
                t.note((2 * i + 1) * step, step * 6 / 10, 0, 91, 0.9);
            }
            t.note(6 * step, hold - 6 * step, 0, 57, 0.8);
            "D2 and G6 (keys 38 91, which inject into two separate regions of the field) struck alternately three times each at velocity 0.9, then A3 (key 57) sustained at velocity 0.8".to_owned()
        }
        "bend" => {
            t.note(0, hold, 0, 57, 0.8);
            t.note(0, hold, 0, 64, 0.8);
            // Up two semitones, back, down two, back: one wheel move every 10 ms.
            let quarter = hold / 5;
            for (seg, (from, to)) in [(0.0f32, 1.0f32), (1.0, 0.0), (0.0, -1.0), (-1.0, 0.0)].iter().enumerate() {
                let start = quarter / 2 + seg as u64 * quarter;
                let steps = (quarter / s(0.010).max(1)).max(1);
                for k in 0..=steps {
                    let value = from + (to - from) * k as f32 / steps as f32;
                    t.at(start + k * quarter / steps, EventKind::PitchBend { channel: 0, value });
                }
            }
            "A3 and E4 (keys 57 64) held at velocity 0.8; pitch wheel up two semitones, back, down two, back (one wheel message every 10 ms)"
                .to_owned()
        }
        "pedal" => {
            let step = hold / 8;
            t.at(0, EventKind::Sustain { channel: 0, down: true });
            for (i, key) in [45u8, 52, 57, 60, 64, 69].iter().enumerate() {
                t.note(i as u64 * step, step / 2, 0, *key, 0.7);
            }
            t.at(hold, EventKind::Sustain { channel: 0, down: false });
            "Arpeggio A2 E3 A3 C4 E4 A4 (keys 45 52 57 60 64 69) of short notes at velocity 0.7 with the sustain pedal down; pedal up at 60 % of the duration"
                .to_owned()
        }
        "velocity" => {
            let step = hold / 4;
            for (i, velocity) in [0.15f32, 0.4, 0.7, 1.0].iter().enumerate() {
                t.note(i as u64 * step, step * 9 / 10, 0, 57, *velocity);
            }
            "A3 four times at velocities 0.15, 0.4, 0.7, 1.0".to_owned()
        }
        "octaves" => {
            let step = hold / 6;
            for (i, key) in [24u8, 36, 48, 60, 72, 84].iter().enumerate() {
                t.note(i as u64 * step, step * 9 / 10, 0, *key, 0.8);
            }
            "C1 C2 C3 C4 C5 C6 (keys 24 … 84) one after another at velocity 0.8".to_owned()
        }
        "steal" => {
            let step = (hold / 40).max(1);
            for i in 0..40u64 {
                let key = 40 + ((i * 7) % 36) as u8;
                on(&mut t, i * step, 0, key, 0.8);
            }
            t.at(hold, EventKind::NoteOff { origin: Origin::Midi, addr: NoteAddr::ALL });
            "Forty overlapping notes that are never released until the end: thirty-two of them steal a voice".to_owned()
        }
        "hits" | "sparse" | "long" => {
            // The phrases the fifth offline round was rendered with (ADR 0008), so that a World preset can be
            // compared with the scene it came from: at 60 seconds the times are that round's.
            let (phrase, what) = match name {
                "hits" => (crate::excitable::HITS, "thirty-one short notes at uneven distances, some in quick succession"),
                "sparse" => (crate::excitable::SPARSE, "twelve notes of three seconds with two of nothing after each"),
                _ => (crate::excitable::LONG, "four long notes: A2, E3, A3, A2"),
            };
            let scale = seconds / 60.0;
            hold = 0;
            for (from, to, key) in phrase {
                let (start, end) = (s(from * scale), s(to * scale));
                t.note(start, (end - start).max(1), 0, *key, 1.0);
                hold = hold.max(end);
            }
            format!("{what}, at velocity 1.0: the phrase `{name}` of the fifth offline round (its times at 60 seconds; they scale with the duration)")
        }
        "silence" => "no notes: the instrument idles (the field still evolves)".to_owned(),
        other => match other.strip_prefix("key").and_then(|n| n.parse::<u8>().ok()).filter(|k| *k < 128) {
            Some(key) => single(&mut t, key, hold),
            None => return Err(format!("unknown fixture `{other}` ({})", NAMES.join(", ")).into()),
        },
    };
    Ok(Scenario { name: name.to_owned(), description, timeline: t, loads: Vec::new(), released_at: hold, frames })
}

/// One event as the manifest prints it.
pub fn event_text(kind: &EventKind) -> String {
    let origin = |o: &Origin| if *o == Origin::Midi { "midi" } else { "native" };
    match kind {
        EventKind::NoteOn { origin: o, channel, key, note_id, velocity } => {
            let id = if *note_id >= 0 { format!(" id{note_id}") } else { String::new() };
            format!("on ch{channel} key{key}{id} vel{velocity} ({})", origin(o))
        }
        EventKind::NoteOff { origin: o, addr } => format!("off ch{} key{} id{} ({})", addr.channel, addr.key, addr.note_id, origin(o)),
        EventKind::NoteChoke { addr } => format!("choke ch{} key{} id{}", addr.channel, addr.key, addr.note_id),
        EventKind::Param { id, plain } => format!("{}={plain}", id.desc().key),
        EventKind::PitchBend { channel, value } => format!("bend ch{channel} {value}"),
        EventKind::Sustain { channel, down } => format!("pedal ch{channel} {}", if *down { "down" } else { "up" }),
        EventKind::AllNotesOff { channel } => format!("all-notes-off ch{channel}"),
        EventKind::AllSoundOff { channel } => format!("all-sound-off ch{channel}"),
        EventKind::ResetControllers { channel } => format!("reset-controllers ch{channel}"),
    }
}

/// Every event and state load of a scenario as `frame: event`, in time order.
pub fn event_list(scenario: &Scenario) -> Vec<String> {
    let mut timeline = scenario.timeline.clone();
    let mut all: Vec<(u64, String)> = timeline.events().iter().map(|(at, kind)| (*at, event_text(kind))).collect();
    for (at, values) in &scenario.loads {
        all.push((*at, format!("state load [{}]", crate::patch_diff(values))));
    }
    all.sort_by_key(|e| e.0);
    all.into_iter().map(|(at, text)| format!("{at}: {text}")).collect()
}

/// The field at one moment of a render.
#[derive(Clone)]
pub struct Snapshot {
    /// Frame the picture was taken before.
    pub frame: u64,
    pub model_time: f64,
    pub mean_v: f64,
    pub std_v: f64,
    /// Standard deviation of the readout quantity `q` at the smoothed Field Blend: the contrast.
    pub std_q: f64,
    pub mass_per_cell: f64,
    /// Mean of the sixteen tile activities.
    pub tile_mean: f64,
    pub v: Vec<f64>,
    pub q: Vec<f64>,
}

/// Photographs the field of `engine` as it is now.
pub fn snapshot(engine: &Engine, frame: u64) -> Snapshot {
    let field = engine.field();
    let stats = field.stats();
    let blend = engine.smoothed(P::FieldBlend);
    let q: Vec<f64> = (0..CELLS).map(|i| q_of(field.u()[i], field.v()[i], blend)).collect();
    let mean_q = q.iter().sum::<f64>() / CELLS as f64;
    let var_q = q.iter().map(|x| (x - mean_q) * (x - mean_q)).sum::<f64>() / CELLS as f64;
    let tiles = tile_activities(field.v());
    Snapshot {
        frame,
        model_time: field.model_time(),
        mean_v: stats.mean_v,
        std_v: stats.var_v.sqrt(),
        std_q: var_q.sqrt(),
        mass_per_cell: stats.mass / (N * N) as f64,
        tile_mean: tiles.iter().sum::<f64>() / tiles.len() as f64,
        v: field.v().to_vec(),
        q,
    }
}

pub struct Rendered {
    pub audio: Stereo,
    /// The engine's meter at the end (counters are cumulative).
    pub meter: Meter,
    /// Largest pre-ceiling peak of the render.
    pub pre_peak: f32,
    /// `true` if nothing was sounding when the render stopped.
    pub ended: bool,
    /// The field at the frames asked for, then at the end of the render.
    pub snapshots: Vec<Snapshot>,
}

/// Solver, readout, voice and output faults, rejected calls and malformed events of a meter.
pub fn fault_count(m: &Meter) -> u32 {
    m.solver_faults + m.readout_faults + m.voice_faults + m.output_faults + m.rejected_calls + m.malformed_events + m.ledger_overflows
}

/// Renders a scenario with the production engine: the nominal length, then
/// on while something sounds, for at most `tail` more frames. The field is
/// photographed before each frame of `pictures` (within the nominal length)
/// and at the end. Blocks are 512 frames, cut shorter at state loads and
/// pictures (the output does not depend on the cut).
pub fn render(values: &ParamValues, rate: f64, scenario: &Scenario, tail: u64, pictures: &[u64]) -> Res<Rendered> {
    const BLOCK: u64 = 512;
    let mut engine = Engine::new(PrepareSpec { sample_rate: rate, max_block: BLOCK as usize }, values)?;
    let mut timeline = scenario.timeline.clone();
    let events = timeline.events().to_vec();
    let mut loads = scenario.loads.clone();
    loads.sort_by_key(|l| l.0);
    let mut pictures: Vec<u64> = pictures.iter().copied().filter(|p| *p < scenario.frames).collect();
    pictures.sort();
    pictures.dedup();
    let mut cuts: Vec<u64> = loads.iter().map(|l| l.0).chain(pictures.iter().copied()).collect();
    cuts.sort();
    let limit = scenario.frames + tail;
    let mut out = Rendered {
        audio: Stereo { l: Vec::with_capacity(limit as usize), r: Vec::with_capacity(limit as usize) },
        meter: Meter::default(),
        pre_peak: 0.0,
        ended: false,
        snapshots: Vec::new(),
    };
    let mut buffer = EventBuffer::new();
    let (mut l, mut r) = ([0.0f32; BLOCK as usize], [0.0f32; BLOCK as usize]);
    let (mut pos, mut next_event, mut next_load, mut next_picture) = (0u64, 0usize, 0usize, 0usize);
    loop {
        while next_load < loads.len() && loads[next_load].0 <= pos {
            engine.restore(&loads[next_load].1);
            next_load += 1;
        }
        while next_picture < pictures.len() && pictures[next_picture] <= pos {
            out.snapshots.push(snapshot(&engine, pos));
            next_picture += 1;
        }
        if pos >= limit || (pos >= scenario.frames && !engine.bank().is_sounding()) {
            break;
        }
        let mut len = BLOCK.min(limit - pos);
        if pos < scenario.frames {
            len = len.min(scenario.frames - pos);
        }
        if let Some(cut) = cuts.iter().find(|c| **c > pos) {
            len = len.min(cut - pos);
        }
        buffer.clear();
        while next_event < events.len() && events[next_event].0 < pos + len {
            buffer.push(events[next_event].0.saturating_sub(pos) as u32, events[next_event].1);
            next_event += 1;
        }
        let n = len as usize;
        let status = engine.process(&buffer, &mut l[..n], &mut r[..n]);
        if status.rejected {
            return Err(format!("fixture `{}`: the engine rejected a call at frame {pos}", scenario.name).into());
        }
        engine.drain_note_ends(|_| true);
        out.meter = engine.take_meter();
        out.pre_peak = out.pre_peak.max(out.meter.pre_peak);
        out.audio.l.extend_from_slice(&l[..n]);
        out.audio.r.extend_from_slice(&r[..n]);
        pos += len;
    }
    if next_event < events.len() {
        return Err(format!("fixture `{}`: {} events lie after the end of the render", scenario.name, events.len() - next_event).into());
    }
    out.ended = !engine.bank().is_sounding();
    out.snapshots.push(snapshot(&engine, pos));
    // Peaks are per meter window; the counters of the last meter are cumulative.
    if !out.audio.is_finite() {
        return Err("the engine produced a non-finite sample during an offline render".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    #[test]
    fn every_fixture_builds_renders_and_is_deterministic() {
        let patch = ParamValues::default().with(P::Release, 120.0);
        for name in NAMES {
            let name = if name == "key<N>" { "key72" } else { name };
            let s = build(name, RATE, 2.0).unwrap();
            let a = render(&patch, RATE, &s, 96_000, &[0, 48_000]).unwrap();
            let b = render(&patch, RATE, &s, 96_000, &[0, 48_000]).unwrap();
            assert!(a.audio.bit_equal(&b.audio), "{name}: two renders differ");
            assert!(a.ended && a.audio.is_finite(), "{name}");
            assert_eq!(fault_count(&a.meter), 0, "{name}");
            assert_eq!(a.snapshots.len(), 3, "{name}: start, middle, end");
            assert_eq!((a.snapshots[0].frame, a.snapshots[0].model_time), (0, 0.0));
            assert!(a.snapshots[2].model_time > a.snapshots[1].model_time && a.snapshots[1].model_time > 0.0, "{name}: the field moved on");
            assert_eq!(a.audio.len() as u64, a.snapshots[2].frame);
            if name == "silence" {
                assert_eq!(a.audio.peak(), 0.0);
                assert_eq!(a.audio.len(), 96_000, "nothing sounds: exactly the nominal length");
            } else {
                assert!(a.audio.peak() > 0.001, "{name} is silent");
                assert!(s.released_at < s.frames);
                assert_eq!((*a.audio.l.last().unwrap(), *a.audio.r.last().unwrap()), (0.0, 0.0), "{name}: ends in silence");
            }
            if name == "steal" {
                assert_eq!(a.meter.steals, 32, "forty notes on eight voices");
            }
            assert!(!event_list(&s).is_empty() || name == "silence");
        }
        assert!(build("nonsense", RATE, 2.0).is_err());
        assert!(build("key200", RATE, 2.0).is_err());
        assert!(build("note", RATE, 0.0).is_err());
        assert!(build("note", 1_000.0, 2.0).is_err());
        assert!(build("note", 44_100.5, 2.0).is_err());
    }

    #[test]
    fn a_tail_of_zero_gives_exactly_the_nominal_length_and_a_load_restarts_the_field() {
        let patch = ParamValues::default();
        let mut s = build("sustain", RATE, 2.0).unwrap();
        let plain = render(&patch, RATE, &s, 0, &[]).unwrap();
        assert_eq!(plain.audio.len(), 96_000);
        assert!(!plain.ended, "the default release is longer than what is left of two seconds");
        // A state load in the middle: the field starts again from the seed.
        s.loads.push((48_000, patch));
        let loaded = render(&patch, RATE, &s, 0, &[]).unwrap();
        let (a, b) = (plain.snapshots.last().unwrap(), loaded.snapshots.last().unwrap());
        assert!(b.model_time < a.model_time, "{} < {}", b.model_time, a.model_time);
        assert!(!plain.audio.bit_equal(&loaded.audio));
        assert!(plain.audio.l[..48_000] == loaded.audio.l[..48_000], "identical up to the load");
        assert!(event_list(&s).iter().any(|e| e.starts_with("48000: state load")));
    }
}
