//! MOR-07 — the state and preset documents, what loading one does to a
//! running engine, the order of loads and automation through the transport,
//! and the isolation of instances.
//!
//! Adapted from Attractor's `at07_state.rs` (ADR 0001, provenance). New
//! here: a state is a recipe for the field, so a load re-creates the seed
//! field on the next tick, and the tests pin exactly what is bit-identical
//! to a newly prepared engine from which sample on.

#[path = "support/mod.rs"]
mod support;

use mor_core::analysis::{Rng, Stereo, Timeline};
use mor_core::engine::Engine;
use mor_core::envelope::Stage;
use mor_core::midi::{EventKind, NoteAddr};
use mor_core::params::{Mode, ParamDesc, ParamId as P, ParamValues, DESCRIPTORS, PARAM_COUNT};
use mor_core::presets::{find, FACTORY};
use mor_core::rt::{
    edit_age, edit_epoch, settle_untaken_restore, EditAge, EditEvent, EditKind, EditQueue, RestoreMailbox, SharedParams, EDIT_EPOCHS,
};
use mor_core::state::{
    validate_description, validate_name, PluginState, Preset, StateError, MAX_DESCRIPTION_BYTES, MAX_NAME_BYTES, MAX_STATE_BYTES,
    PRESET_EXTENSION, PRESET_KIND, STATE_KIND, STATE_VERSION,
};
use std::sync::Arc;
use support::{engine, field_bits, midi_on, native_on, param, play, random_patch, render_with_restores, run, same_field};

const FS: f64 = 48_000.0;
/// Samples between two ticks at 48 kHz.
const TICK: usize = 800;

/// The exact bytes of the default state. Changing them is a schema change:
/// saved sessions hold these documents.
const DEFAULT_DOCUMENT: &str = r#"{
  "kind": "morphogenesis-state",
  "version": 3,
  "params": {
    "mode": 0,
    "feed": 0.035,
    "kill": 0.06,
    "diffusion_u": 0.16,
    "diffusion_ratio": 0.5,
    "evolution": 180.0,
    "freeze": 0,
    "seed": 2026,
    "injection": 0.35,
    "inject_radius": 4,
    "field_blend": 0.65,
    "scan_path": 0,
    "scan_x": 0.5,
    "scan_y": 0.5,
    "scan_radius": 0.32,
    "width": 0.3,
    "anchor": 0.2,
    "spectral_tilt": 0.25,
    "colony_decay": 0.7,
    "colony_inharm": 0.35,
    "colony_excite": 0.65,
    "attack_ms": 25.0,
    "decay_ms": 350.0,
    "sustain": 0.75,
    "release_ms": 1000.0,
    "velocity": 0.8,
    "output_db": -6.0,
    "motion_rate": 0.05,
    "drift_feed": 0.0,
    "drift_kill": 0.0,
    "drift_diffusion": 0.0,
    "scan_orbit": 0.0,
    "scan_spin": 0.0,
    "scan_breathe": 0.0,
    "scan_morph": 0.0,
    "probe_cross": 0.0,
    "spectrum_focus": 0.0,
    "spectrum_angle": 0.0,
    "spectrum_spin": 0.0,
    "disturb_rate": 0.0,
    "world": 0
  }
}
"#;

/// The default state as version 1 wrote it (27 parameters). Still read (ADR 0006).
const V1_DOCUMENT: &str = r#"{
  "kind": "morphogenesis-state",
  "version": 1,
  "params": {
    "mode": 0,
    "feed": 0.035,
    "kill": 0.06,
    "diffusion_u": 0.16,
    "diffusion_ratio": 0.5,
    "evolution": 180.0,
    "freeze": 0,
    "seed": 2026,
    "injection": 0.35,
    "inject_radius": 4,
    "field_blend": 0.65,
    "scan_path": 0,
    "scan_x": 0.5,
    "scan_y": 0.5,
    "scan_radius": 0.32,
    "width": 0.3,
    "anchor": 0.2,
    "spectral_tilt": 0.25,
    "colony_decay": 0.7,
    "colony_inharm": 0.35,
    "colony_excite": 0.65,
    "attack_ms": 25.0,
    "decay_ms": 350.0,
    "sustain": 0.75,
    "release_ms": 1000.0,
    "velocity": 0.8,
    "output_db": -6.0
  }
}
"#;

/// A patch of awkward values: thirds and irrationals must survive exactly.
fn sample() -> PluginState {
    let mut p = ParamValues::default();
    for (i, d) in DESCRIPTORS.iter().enumerate() {
        p.0[i] = d.to_plain(((i as f64 + 1.0) / 3.0).fract() * 0.987_654_321 + 0.001);
    }
    p.0[P::Evolution.index()] = 100.0 * std::f64::consts::GOLDEN_RATIO;
    p.0[P::Feed.index()] = 0.1 / 3.0;
    p.0[P::OutputDb.index()] = -std::f64::consts::PI;
    assert!(p.is_valid());
    PluginState { params: p }
}

fn number(v: f64) -> String {
    serde_json::to_string(&v).unwrap()
}

fn text_of(d: &ParamDesc, v: f64) -> String {
    if d.is_stepped() {
        format!("{}", v as i64)
    } else {
        number(v)
    }
}

fn doc_with(params: &str) -> Vec<u8> {
    format!(r#"{{"kind":"{STATE_KIND}","version":3,"params":{params}}}"#).into_bytes()
}

fn default_params_json() -> String {
    let body: Vec<String> = DESCRIPTORS.iter().map(|d| format!("\"{}\":{}", d.key, text_of(d, d.default))).collect();
    format!("{{{}}}", body.join(","))
}

/// What an adapter does with a document: validate all of it, then apply.
fn load(e: &mut Engine, bytes: &[u8]) -> Result<(), StateError> {
    let state = PluginState::from_bytes(bytes)?;
    e.restore(&state.params);
    Ok(())
}

/// An engine in the middle of a performance, and a check that a rejected
/// document left every part of it alone.
struct Witness {
    e: Engine,
    patch: ParamValues,
    field: Vec<u64>,
}

impl Witness {
    fn new() -> Witness {
        let patch = sample().params.with(P::Freeze, 0.0);
        let mut e = engine(FS, &patch);
        play(&mut e, &[(0, midi_on(0, 60)), (10, native_on(1, 67, 5))], 2000);
        let field = field_bits(&e);
        Witness { e, patch, field }
    }

    fn refuses(&mut self, bytes: &[u8]) -> StateError {
        let error = load(&mut self.e, bytes).expect_err("an invalid document was accepted");
        assert_eq!(*self.e.values(), self.patch, "a rejected document changed the patch: {}", String::from_utf8_lossy(bytes));
        assert!(!self.e.reseed_pending() && field_bits(&self.e) == self.field && self.e.active_voices() == 2);
        error
    }
}

// --------------------------------------------------------------- the documents

#[test]
fn default_document_bytes_and_the_schema_are_pinned() {
    assert_eq!(String::from_utf8(PluginState::default().to_bytes()).unwrap(), DEFAULT_DOCUMENT);
    assert_eq!(
        (STATE_KIND, PRESET_KIND, STATE_VERSION, PRESET_EXTENSION),
        ("morphogenesis-state", "morphogenesis-preset", 3, "morphogenesispreset")
    );
    assert_eq!((MAX_STATE_BYTES, MAX_NAME_BYTES, MAX_DESCRIPTION_BYTES), (65_536, 128, 512));
    // The identities of every parameter, in order: ID, key, whole-number or not (TDD §7).
    let ids: Vec<(u32, &str, bool)> = DESCRIPTORS.iter().map(|d| (d.id.id(), d.key, d.is_stepped())).collect();
    assert_eq!(
        ids,
        vec![
            (100, "mode", true),
            (101, "feed", false),
            (102, "kill", false),
            (103, "diffusion_u", false),
            (104, "diffusion_ratio", false),
            (105, "evolution", false),
            (106, "freeze", true),
            (107, "seed", true),
            (108, "injection", false),
            (109, "inject_radius", true),
            (110, "field_blend", false),
            (111, "scan_path", true),
            (112, "scan_x", false),
            (113, "scan_y", false),
            (114, "scan_radius", false),
            (115, "width", false),
            (116, "anchor", false),
            (117, "spectral_tilt", false),
            (118, "colony_decay", false),
            (119, "colony_inharm", false),
            (120, "colony_excite", false),
            (121, "attack_ms", false),
            (122, "decay_ms", false),
            (123, "sustain", false),
            (124, "release_ms", false),
            (125, "velocity", false),
            (126, "output_db", false),
            (127, "motion_rate", false),
            (128, "drift_feed", false),
            (129, "drift_kill", false),
            (130, "drift_diffusion", false),
            (131, "scan_orbit", false),
            (132, "scan_spin", false),
            (133, "scan_breathe", false),
            (134, "scan_morph", false),
            (135, "probe_cross", false),
            (136, "spectrum_focus", false),
            (137, "spectrum_angle", false),
            (138, "spectrum_spin", false),
            (139, "disturb_rate", false),
            (140, "world", true),
        ]
    );
    assert_eq!(PARAM_COUNT, 41);
    // The keys appear in the document in schema order, once each, and nothing else does.
    let mut from = 0;
    for d in DESCRIPTORS.iter() {
        let at = DEFAULT_DOCUMENT[from..].find(&format!("\"{}\":", d.key)).unwrap_or_else(|| panic!("{} is out of order", d.key));
        from += at + 1;
    }
    assert_eq!(
        DEFAULT_DOCUMENT.matches('"').count(),
        2 * (3 + PARAM_COUNT) + 2,
        "three top-level keys, 41 parameter keys, one string value"
    );
    // The document of the TDD (§9), written the way a person would: whole numbers for whole values.
    // It is a version 1 document: the thirteen parameters of ADR 0006 take their defaults.
    let tdd = br#"{
      "kind": "morphogenesis-state",
      "version": 1,
      "params": {
        "mode": 0, "feed": 0.035, "kill": 0.060, "diffusion_u": 0.16,
        "diffusion_ratio": 0.5, "evolution": 180.0, "freeze": 0, "seed": 2026,
        "injection": 0.35, "inject_radius": 4, "field_blend": 0.65,
        "scan_path": 0, "scan_x": 0.5, "scan_y": 0.5, "scan_radius": 0.32,
        "width": 0.3, "anchor": 0.2, "spectral_tilt": 0.25,
        "colony_decay": 0.7, "colony_inharm": 0.35, "colony_excite": 0.65,
        "attack_ms": 25, "decay_ms": 350, "sustain": 0.75, "release_ms": 1000,
        "velocity": 0.8, "output_db": -6
      }
    }"#;
    let parsed = PluginState::from_bytes(tdd).unwrap();
    for id in P::ALL {
        assert_eq!(parsed.params.get(id).to_bits(), ParamValues::default().get(id).to_bits(), "{id:?}");
    }
    assert_eq!(parsed.to_bytes(), DEFAULT_DOCUMENT.as_bytes(), "and it is written back in the canonical form");
}

#[test]
fn every_parameter_round_trips_bit_exactly_at_extreme_and_awkward_values() {
    let check = |p: ParamValues, what: &str| {
        assert!(p.is_valid(), "{what}");
        let bytes = PluginState::new(p).to_bytes();
        assert!(bytes.len() < 2048, "{what}: {} bytes", bytes.len());
        let back = PluginState::from_bytes(&bytes).unwrap_or_else(|e| panic!("{what}: {e}"));
        for id in P::ALL {
            assert_eq!(back.params.get(id).to_bits(), p.get(id).to_bits(), "{what}: {id:?} {} became {}", p.get(id), back.params.get(id));
        }
        assert_eq!(back.to_bytes(), bytes, "{what}: serializing again gives identical bytes");
    };
    check(sample().params, "awkward values");
    check(ParamValues::default(), "defaults");
    // Both ends of every range, and the nearest representable neighbours inside them.
    check(ParamValues(std::array::from_fn(|i| DESCRIPTORS[i].min)), "every minimum");
    check(ParamValues(std::array::from_fn(|i| DESCRIPTORS[i].max)), "every maximum");
    let inside = |d: &ParamDesc, v: f64| if d.is_stepped() { v } else { v.clamp(d.min, d.max) };
    check(
        ParamValues(std::array::from_fn(|i| {
            let d = &DESCRIPTORS[i];
            if d.is_stepped() {
                d.min + 1.0
            } else if d.min == 0.0 {
                // The smallest value that is not taken as zero at admission.
                1.0e-30
            } else {
                inside(d, d.min.next_up())
            }
        })),
        "just above every minimum",
    );
    check(
        ParamValues(std::array::from_fn(|i| {
            let d = &DESCRIPTORS[i];
            if d.is_stepped() {
                d.max - 1.0
            } else {
                inside(d, d.max.next_down())
            }
        })),
        "just below every maximum",
    );
    // One parameter at a time over values with long decimal expansions.
    let mut rng = Rng(7);
    for d in DESCRIPTORS.iter() {
        for _ in 0..200 {
            let v = d.to_plain(rng.unit());
            let p = ParamValues::default().with(d.id, v);
            let back = PluginState::from_bytes(&PluginState::new(p).to_bytes()).unwrap();
            assert_eq!(back.params.get(d.id).to_bits(), p.get(d.id).to_bits(), "{}: {v}", d.key);
        }
    }
    // Whole patches.
    for _ in 0..200 {
        check(random_patch(&mut rng), "a random patch");
    }
    // Stepped parameters are written as integers, never with a fraction or an exponent.
    let text = String::from_utf8(PluginState::new(ParamValues(std::array::from_fn(|i| DESCRIPTORS[i].max))).to_bytes()).unwrap();
    for (key, value) in [("mode", "2"), ("freeze", "1"), ("seed", "65535"), ("inject_radius", "6"), ("scan_path", "2")] {
        assert!(text.contains(&format!("\"{key}\": {value},\n")), "{key}: {text}");
    }
    // Key order does not matter to the reader, and a whole value may be written with a fraction of zero.
    let mut keys: Vec<String> = DESCRIPTORS.iter().rev().map(|d| format!("\"{}\":{}", d.key, text_of(d, d.default))).collect();
    let seed = keys.iter().position(|k| k.starts_with("\"seed\"")).unwrap();
    keys[seed] = "\"seed\":2026.0".into();
    let reordered = format!(r#"{{"params":{{{}}},"version":3,"kind":"{STATE_KIND}"}}"#, keys.join(","));
    assert_eq!(PluginState::from_bytes(reordered.as_bytes()).unwrap(), PluginState::default());
    // A magnitude below 1e-30 is zero when it enters the instrument, here as everywhere.
    let tiny = String::from_utf8(doc_with(&default_params_json().replace("\"injection\":0.35", "\"injection\":1e-31"))).unwrap();
    assert_eq!(PluginState::from_bytes(tiny.as_bytes()).unwrap().params.get(P::Injection).to_bits(), 0f64.to_bits());
}

#[test]
fn rejects_wrong_kind_and_version() {
    let mut witness = Witness::new();
    let text = DEFAULT_DOCUMENT.to_owned();
    let cases = [
        (text.replace(STATE_KIND, PRESET_KIND), StateError::WrongKind),
        (text.replace(STATE_KIND, "attractor-state"), StateError::WrongKind),
        (text.replace(STATE_KIND, "Morphogenesis-State"), StateError::WrongKind),
        (text.replace(STATE_KIND, ""), StateError::WrongKind),
        (text.replace("\"kind\": \"morphogenesis-state\"", "\"kind\": 7"), StateError::WrongKind),
        (text.replace("\"kind\": \"morphogenesis-state\"", "\"kind\": null"), StateError::WrongKind),
        (text.replace("  \"kind\": \"morphogenesis-state\",\n", ""), StateError::WrongKind),
        (text.replace("\"version\": 3", "\"version\": 4"), StateError::UnsupportedVersion),
        // A version 1 document has the first 27 keys only.
        (text.replace("\"version\": 3", "\"version\": 1"), StateError::UnknownKey("params.motion_rate".into())),
        // A version 2 document has the first 40.
        (text.replace("\"version\": 3", "\"version\": 2"), StateError::UnknownKey("params.world".into())),
        (text.replace("\"version\": 3", "\"version\": 0"), StateError::UnsupportedVersion),
        (text.replace("\"version\": 3", "\"version\": -1"), StateError::UnsupportedVersion),
        (text.replace("\"version\": 3", "\"version\": \"1\""), StateError::UnsupportedVersion),
        (text.replace("\"version\": 3", "\"version\": 1.0"), StateError::UnsupportedVersion),
        (text.replace("\"version\": 3", "\"version\": 1e0"), StateError::UnsupportedVersion),
        (text.replace("\"version\": 3", "\"version\": 1.5"), StateError::UnsupportedVersion),
        (text.replace("\"version\": 3", "\"version\": true"), StateError::UnsupportedVersion),
        (text.replace("\"version\": 3", "\"version\": [1]"), StateError::UnsupportedVersion),
        (text.replace("\"version\": 3", "\"version\": 18446744073709551617"), StateError::UnsupportedVersion),
        (text.replace("  \"version\": 3,\n", ""), StateError::UnsupportedVersion),
    ];
    for (t, want) in cases {
        assert_ne!(t, text, "the case changes the document");
        assert_eq!(witness.refuses(t.as_bytes()), want, "{t}");
    }
    assert!(load(&mut witness.e, text.as_bytes()).is_ok(), "the untouched document loads");
}

#[test]
fn rejects_malformed_truncated_duplicate_and_trailing_content() {
    let mut witness = Witness::new();
    let good = PluginState::default().to_bytes();
    let all = default_params_json();
    let feed = "\"feed\":0.035";
    assert!(all.contains(feed));
    let mut malformed: Vec<Vec<u8>> = vec![
        b"".to_vec(),
        b" ".to_vec(),
        b"null".to_vec(),
        b"[]".to_vec(),
        b"42".to_vec(),
        b"\"morphogenesis-state\"".to_vec(),
        b"{".to_vec(),
        b"\xff\xfe\x00".to_vec(),
        // A raw control character inside a string, and bytes that are not UTF-8, in an otherwise complete document.
        String::from_utf8(good.clone()).unwrap().replace("morphogenesis-state", "morphogenesis-state\u{0}").into_bytes(),
        [&good[..20], b"\xc3\x28", &good[20..]].concat(),
        // Duplicate keys at every level, also when both values agree.
        doc_with(&all.replace(feed, "\"feed\":0.03,\"feed\":0.04")),
        doc_with(&all.replace(feed, "\"feed\":0.035,\"feed\":0.035")),
        doc_with(&format!("{},\"mode\":0}}", &all[..all.len() - 1])),
        format!(r#"{{"kind":"{STATE_KIND}","kind":"{STATE_KIND}","version":3,"params":{all}}}"#).into_bytes(),
        format!(r#"{{"kind":"{STATE_KIND}","version":3,"version":3,"params":{all}}}"#).into_bytes(),
        format!(r#"{{"kind":"{STATE_KIND}","version":3,"params":{all},"params":{all}}}"#).into_bytes(),
        // Numbers that are not finite numbers.
        doc_with(&all.replace(feed, "\"feed\":1e999")),
        doc_with(&all.replace(feed, "\"feed\":-1e999")),
        doc_with(&all.replace(feed, "\"feed\":NaN")),
        doc_with(&all.replace(feed, "\"feed\":Infinity")),
        doc_with(&all.replace(feed, "\"feed\":-Infinity")),
        doc_with(&all.replace(feed, "\"feed\":0x10")),
        doc_with(&all.replace(feed, "\"feed\":.035")),
        doc_with(&all.replace(feed, "\"feed\":0.035,")),
        // Trailing content after a complete document.
        [good.as_slice(), b"{}"].concat(),
        [good.as_slice(), b"x"].concat(),
        [good.as_slice(), b"\0"].concat(),
        [good.as_slice(), good.as_slice()].concat(),
        // Comments and single quotes are not JSON.
        [b"// state\n".as_slice(), good.as_slice()].concat(),
        String::from_utf8(good.clone()).unwrap().replace('"', "'").into_bytes(),
    ];
    // Every proper prefix of a valid document that ends before its closing brace is rejected.
    for cut in 0..good.len() - 1 {
        malformed.push(good[..cut].to_vec());
    }
    for m in malformed {
        let error = witness.refuses(&m);
        assert!(matches!(error, StateError::Malformed(_)), "{:?} -> {error:?}", String::from_utf8_lossy(&m));
    }
    // Trailing whitespace is not content; the document without its final newline is complete.
    assert!(PluginState::from_bytes(&[good.as_slice(), b" \n\t\r\n "].concat()).is_ok());
    assert!(PluginState::from_bytes(&good[..good.len() - 1]).is_ok());
    // Deep nesting is refused by the parser's recursion limit, not by a stack overflow.
    let deep = format!("{}{}", "[".repeat(20_000), "]".repeat(20_000));
    witness.refuses(format!(r#"{{"kind":"{STATE_KIND}","x":{deep}}}"#).as_bytes());
}

#[test]
fn rejects_missing_unknown_out_of_range_and_fractional_values_without_clamping() {
    let mut witness = Witness::new();
    let all = default_params_json();
    for d in DESCRIPTORS.iter() {
        let without: Vec<String> =
            DESCRIPTORS.iter().filter(|o| o.key != d.key).map(|o| format!("\"{}\":{}", o.key, text_of(o, o.default))).collect();
        let doc = doc_with(&format!("{{{}}}", without.join(",")));
        assert_eq!(witness.refuses(&doc), StateError::MissingKey(format!("params.{}", d.key)));
    }
    assert_eq!(witness.refuses(&doc_with("{}")), StateError::MissingKey("params.mode".into()));
    // Unknown keys at each level, the neighbouring instrument's and misspelt ones included.
    for extra in ["cutoff", "rate", "model", "Mode", "mode ", "feed_f", ""] {
        let doc = doc_with(&all.replacen('{', &format!("{{\"{extra}\":0.5,"), 1));
        assert_eq!(witness.refuses(&doc), StateError::UnknownKey(format!("params.{extra}")));
    }
    for extra in ["ui", "field", "voices", "name", "description", "Kind"] {
        let top = format!(r#"{{"kind":"{STATE_KIND}","version":3,"params":{all},"{extra}":{{}}}}"#);
        assert_eq!(witness.refuses(top.as_bytes()), StateError::UnknownKey(extra.into()));
    }
    let no_params = format!(r#"{{"kind":"{STATE_KIND}","version":3}}"#);
    assert_eq!(witness.refuses(no_params.as_bytes()), StateError::MissingKey("params".into()));
    for d in DESCRIPTORS.iter() {
        let key = format!("\"{}\":{}", d.key, text_of(d, d.default));
        assert!(all.contains(&key));
        let mut bad: Vec<String> = vec![
            number(d.max + 1.0),
            number(d.min - 1.0),
            "1e300".into(),
            "-1e300".into(),
            "\"1\"".into(),
            format!("\"{}\"", text_of(d, d.default)),
            "null".into(),
            "true".into(),
            "false".into(),
            "[1]".into(),
            "{}".into(),
            format!("{{\"value\":{}}}", text_of(d, d.default)),
        ];
        if d.is_stepped() {
            // Discrete fields must be whole numbers: nothing is rounded.
            bad.push(number(d.min + 0.5));
            bad.push(number(d.max - 1.0e-9));
            bad.push(number(d.min + 1.0e-9));
            bad.push(format!("{}", d.max as i64 + 1));
            bad.push(format!("{}", d.min as i64 - 1));
        } else {
            // One step outside a range is outside: nothing is clamped.
            bad.push(number(d.max.next_up()));
            bad.push(number(d.min.next_down()));
            bad.push(number(d.max + 1.0e-6));
            bad.push(number(d.min - 1.0e-6));
        }
        for b in bad {
            let doc = doc_with(&all.replace(&key, &format!("\"{}\":{b}", d.key)));
            assert_eq!(witness.refuses(&doc), StateError::BadValue(format!("params.{}", d.key)), "{} = {b}", d.key);
        }
    }
    for bad in ["[]", "3", "null", "\"x\"", "true"] {
        assert_eq!(witness.refuses(&doc_with(bad)), StateError::BadValue("params".into()));
    }
    // The first failure is reported; the document is not applied in part.
    let two = all.replace("\"feed\":0.035", "\"feed\":0.05").replace("\"output_db\":-6.0", "\"output_db\":99.0");
    assert_eq!(witness.refuses(&doc_with(&two)), StateError::BadValue("params.output_db".into()));
    assert_ne!(witness.e.values().get(P::Feed), 0.05, "the valid half of a rejected document was not applied");
}

#[test]
fn size_limit_is_enforced_before_parsing() {
    let mut witness = Witness::new();
    let mut big = doc_with(&default_params_json());
    big.resize(MAX_STATE_BYTES + 1, b' ');
    assert_eq!(witness.refuses(&big), StateError::TooLarge(MAX_STATE_BYTES + 1));
    big.truncate(MAX_STATE_BYTES);
    assert_eq!(PluginState::from_bytes(&big).unwrap(), PluginState::default(), "exactly 64 KiB is admitted");
    // Size is judged first: megabytes of garbage are not parsed.
    assert_eq!(witness.refuses(&vec![b'['; 8 << 20]), StateError::TooLarge(8 << 20));
    let preset = Preset { name: "A".into(), description: String::new(), params: ParamValues::default() };
    let mut big = preset.to_bytes();
    big.resize(MAX_STATE_BYTES + 1, b'\n');
    assert_eq!(Preset::from_bytes(&big).unwrap_err(), StateError::TooLarge(MAX_STATE_BYTES + 1));
}

#[test]
fn presets_carry_a_name_and_an_optional_description_and_are_not_states() {
    let p =
        Preset { name: "Glass “Cathédrale” 光".into(), description: "Hold a chord.\nThen let go.".into(), params: sample().params };
    let bytes = p.to_bytes();
    let back = Preset::from_bytes(&bytes).unwrap();
    assert_eq!(back, p);
    assert_eq!(back.to_bytes(), bytes);
    for id in P::ALL {
        assert_eq!(back.params.get(id).to_bits(), p.params.get(id).to_bits());
    }
    // No description: the key is not written, and reads back as empty.
    let bare = Preset { name: "A".into(), description: String::new(), params: ParamValues::default() };
    let text = String::from_utf8(bare.to_bytes()).unwrap();
    assert!(
        !text.contains("description")
            && text.starts_with("{\n  \"kind\": \"morphogenesis-preset\",\n  \"version\": 3,\n  \"name\": \"A\",\n")
    );
    assert_eq!(Preset::from_bytes(text.as_bytes()).unwrap(), bare);
    // The parameters of a preset are the parameters of a state, byte for byte.
    assert!(text.ends_with(&DEFAULT_DOCUMENT[DEFAULT_DOCUMENT.find("  \"params\"").unwrap()..]));
    // A state is not a preset and a preset is not a state.
    assert_eq!(Preset::from_bytes(DEFAULT_DOCUMENT.as_bytes()).unwrap_err(), StateError::WrongKind);
    assert_eq!(PluginState::from_bytes(&bytes).unwrap_err(), StateError::WrongKind);
    let as_state = text.replace(PRESET_KIND, STATE_KIND);
    assert_eq!(PluginState::from_bytes(as_state.as_bytes()).unwrap_err(), StateError::UnknownKey("name".into()));
    // Names: 1 to 128 bytes of UTF-8, no control characters, no padding.
    let with_name = |json_name: &str| text.replace("\"name\": \"A\"", &format!("\"name\": {json_name}"));
    assert!(Preset::from_bytes(with_name(&format!("\"{}\"", "x".repeat(128))).as_bytes()).is_ok());
    assert!(Preset::from_bytes(with_name(&format!("\"{}\"", "光".repeat(42))).as_bytes()).is_ok(), "126 bytes in 42 characters");
    for bad in [
        format!("\"{}\"", "x".repeat(129)),
        format!("\"{}\"", "光".repeat(43)),
        "\"\"".into(),
        "\"   \"".into(),
        "\" padded \"".into(),
        "\"tab\\tname\"".into(),
        "\"line\\nbreak\"".into(),
        "\"nul\\u0000\"".into(),
        "\"escape\\u001b[0m\"".into(),
        "\"del\\u007f\"".into(),
        "7".into(),
        "null".into(),
        "[\"A\"]".into(),
    ] {
        assert_eq!(Preset::from_bytes(with_name(&bad).as_bytes()).unwrap_err(), StateError::BadValue("name".into()), "{bad}");
    }
    assert!(validate_name("A").is_ok() && validate_name(&"é".repeat(64)).is_ok() && validate_name(&"é".repeat(65)).is_err());
    // Descriptions: at most 512 bytes; a line break is the one control character allowed.
    let with_description = |json: &str| text.replace("\"name\": \"A\",", &format!("\"name\": \"A\", \"description\": {json},"));
    assert!(Preset::from_bytes(with_description(&format!("\"{}\"", "d".repeat(MAX_DESCRIPTION_BYTES))).as_bytes()).is_ok());
    assert!(Preset::from_bytes(with_description("\"two\\nlines\"").as_bytes()).is_ok());
    assert_eq!(Preset::from_bytes(with_description("\"\"").as_bytes()).unwrap().description, "", "an empty description is no description");
    for bad in [
        format!("\"{}\"", "d".repeat(MAX_DESCRIPTION_BYTES + 1)),
        format!("\"{}\"", "光".repeat(171)),
        "5".into(),
        "null".into(),
        "\"bell\\u0007\"".into(),
        "\"tab\\there\"".into(),
        "\"return\\r\"".into(),
    ] {
        assert_eq!(Preset::from_bytes(with_description(&bad).as_bytes()).unwrap_err(), StateError::BadValue("description".into()), "{bad}");
    }
    assert!(validate_description(&"d".repeat(512)).is_ok() && validate_description(&"d".repeat(513)).is_err());
    assert_eq!(Preset::from_bytes(text.replace("  \"name\": \"A\",\n", "").as_bytes()).unwrap_err(), StateError::MissingKey("name".into()));
    assert_eq!(
        Preset::from_bytes(text.replace("\"name\": \"A\",", "\"name\": \"A\", \"author\": \"x\",").as_bytes()).unwrap_err(),
        StateError::UnknownKey("author".into())
    );
    assert!(matches!(
        Preset::from_bytes(text.replace("\"name\": \"A\",", "\"name\": \"A\", \"name\": \"A\",").as_bytes()).unwrap_err(),
        StateError::Malformed(_)
    ));
    // The parameters are validated as strictly as a state's.
    assert_eq!(
        Preset::from_bytes(text.replace("\"seed\": 2026", "\"seed\": 2026.5").as_bytes()).unwrap_err(),
        StateError::BadValue("params.seed".into())
    );
    assert_eq!(
        Preset::from_bytes(text.replace("\"version\": 3", "\"version\": 1.0").as_bytes()).unwrap_err(),
        StateError::UnsupportedVersion
    );
    // No paths, no code: a preset is these keys and nothing else.
    assert_eq!(text.matches('"').count(), 2 * (4 + PARAM_COUNT) + 2 * 2, "four top-level keys, 41 parameter keys, two string values");
    // Every factory patch is a valid preset document that survives a round trip exactly.
    for f in FACTORY.iter() {
        assert!(f.values().is_valid(), "{}", f.name);
        validate_name(f.name).unwrap();
        validate_description(f.description).unwrap();
        let doc = f.to_preset();
        assert_eq!(Preset::from_bytes(&doc.to_bytes()).unwrap(), doc, "{}", f.name);
        assert_eq!(find(f.name).unwrap().name, f.name);
    }
    assert!(find("No Such Patch").is_none());
}

// ----------------------------------------------- a state is a recipe, not a world

#[test]
fn a_state_holds_the_patch_and_nothing_of_the_transient_world() {
    let v = sample().params.with(P::Freeze, 0.0).with(P::Mode, 2.0).with(P::DisturbRate, 0.0);
    let at_rest = PluginState::new(v).to_bytes();
    let mut e = engine(FS, &v);
    assert_eq!(PluginState::new(*e.values()).to_bytes(), at_rest);
    // A performance: held notes on two channels, a pedal, a bend, injections, an evolved field.
    let mut timeline = Timeline::new();
    timeline.note(0, 30_000, 0, 57, 0.9);
    timeline.note(100, 30_000, 2, 64, 0.7);
    timeline.at(50, EventKind::PitchBend { channel: 0, value: -1.0 });
    timeline.at(60, EventKind::Sustain { channel: 2, down: true });
    let before = field_bits(&e);
    let (played, log) = render_with_restores(&mut e, &mut timeline.clone(), 20_000, &[512], &[]);
    assert!(field_bits(&e) != before && e.active_voices() == 2 && log.last.injections == 2 && played.peak() > 0.001);
    let saved = PluginState::new(*e.values()).to_bytes();
    assert_eq!(saved, at_rest, "playing does not change what is saved: no field, voices, bends or pedals");
    assert!(saved.len() < 2048, "41 numbers, not 8192 cells: {} bytes", saved.len());
    let text = String::from_utf8(saved.clone()).unwrap();
    assert_eq!(text.matches('"').count(), 2 * (3 + PARAM_COUNT) + 2);
    assert_eq!(text.matches(':').count(), 3 + PARAM_COUNT, "one value per key and no nested data");
    // A new instance with that state plays the same timeline to the same bits, and grows the same field.
    let restored = PluginState::from_bytes(&saved).unwrap().params;
    let mut again = engine(FS, &restored);
    let (replayed, _) = render_with_restores(&mut again, &mut timeline, 20_000, &[333], &[]);
    assert!(replayed.bit_equal(&played) && same_field(&again, &e));
    // An automated value is in the document at once, also when it arrived in a zero-frame flush.
    play(&mut e, &[(0, param(P::Width, 0.123)), (0, param(P::Seed, 4.0))], 0);
    let flushed = PluginState::from_bytes(&PluginState::new(*e.values()).to_bytes()).unwrap().params;
    assert_eq!((flushed.get(P::Width), flushed.seed()), (0.123, 4));
    // Every factory patch plays through a save and a load unchanged.
    for f in FACTORY.iter() {
        let note = [(0u32, midi_on(0, 57))];
        let direct = play(&mut engine(FS, &f.values()), &note, 4000);
        let through = PluginState::from_bytes(&PluginState::new(f.values()).to_bytes()).unwrap().params;
        assert!(direct.bit_equal(&play(&mut engine(FS, &through), &note, 4000)), "{}", f.name);
    }
}

#[test]
fn a_load_rebuilds_the_seed_field_on_the_next_tick_even_when_the_seed_is_unchanged() {
    let v = ParamValues::default();
    // An arbitrary sample, 300 samples after the fifth tick.
    let at = 5 * TICK + 300;
    let evolved = || {
        let mut e = engine(FS, &v);
        play(&mut e, &[(0, midi_on(0, 60)), (100, midi_on(1, 31)), (2000, EventKind::NoteChoke { addr: NoteAddr::ALL })], at);
        assert_eq!((e.ticks(), e.field().steps()), (5, 30));
        e
    };
    let mut loaded = evolved();
    let before = field_bits(&loaded);
    assert!(before != field_bits(&engine(FS, &v)), "the field has grown away from its seed");
    loaded.restore(&v);
    assert!(loaded.reseed_pending() && *loaded.values() == v);
    assert!(field_bits(&loaded) == before, "nothing happens to the field at the load itself");
    run(&mut loaded, TICK - 300 - 1);
    assert!(field_bits(&loaded) == before && loaded.reseed_pending() && loaded.ticks() == 5, "nor before the next tick");
    run(&mut loaded, 1);
    assert_eq!((loaded.ticks(), loaded.reseed_pending(), loaded.field().steps(), loaded.field().model_time()), (6, false, 6, 3.0));
    // That tick's field is the first tick's field of a newly prepared engine.
    let mut fresh = engine(FS, &v);
    run(&mut fresh, TICK);
    assert!(same_field(&loaded, &fresh), "the seed field was re-created and stepped once");
    // And it stays on that engine's trajectory, tick for tick.
    for _ in 0..5 {
        run(&mut loaded, 3 * TICK);
        run(&mut fresh, 3 * TICK);
        assert!(same_field(&loaded, &fresh));
    }
    // Without the load the field would have gone on from where it was.
    let mut unloaded = evolved();
    run(&mut unloaded, 16 * TICK - 300);
    assert!(unloaded.ticks() == loaded.ticks() && !same_field(&unloaded, &loaded), "the comparison can tell");
    // A document that only changes controls without a smoother gives the same guarantee
    // against an engine prepared with it: seed, engine, injection, path, envelope times.
    let other = v.with(P::Seed, 99.0).with(P::Mode, 2.0).with(P::ScanPath, 1.0).with(P::InjectRadius, 6.0).with(P::Release, 77.0);
    let mut loaded = evolved();
    load(&mut loaded, &PluginState::new(other).to_bytes()).unwrap();
    run(&mut loaded, 3 * TICK - 300);
    let mut fresh = engine(FS, &other);
    run(&mut fresh, 3 * TICK);
    assert!(loaded.field().seed() == 99 && same_field(&loaded, &fresh));
    // A document that moves a smoothed control is in the patch at once, heard as a glide, and
    // the field restarts from the seed under the gliding chemistry.
    let glide = v.with(P::Feed, 0.02).with(P::Evolution, 480.0).with(P::OutputDb, 0.0);
    let mut loaded = evolved();
    loaded.restore(&glide);
    assert_eq!((*loaded.values(), loaded.smoothed(P::Feed)), (glide, 0.035));
    run(&mut loaded, 1);
    assert!(loaded.smoothed(P::Feed) < 0.035 && loaded.smoothed(P::Feed) > 0.0349 && !loaded.controls_settled());
    run(&mut loaded, 48_000);
    assert!(loaded.controls_settled());
    assert_eq!((loaded.smoothed(P::Feed), loaded.smoothed(P::Evolution), loaded.smoothed(P::OutputDb)), (0.02, 480.0, 1.0));
    assert_eq!(loaded.field().seed(), 2026);
}

/// The performance after a load: a held Scan note right away, short notes
/// that disturb the field before and after the reseed tick, then Spectrum
/// and Colony notes, a bend and a steal's worth of polyphony.
fn after_the_load() -> Timeline {
    let mut t = Timeline::new();
    t.at(100, native_on(0, 57, 1));
    t.note(150, 500, 1, 40, 0.8);
    t.note(900, 300, 1, 90, 1.0);
    t.param(1299, P::Mode, 2.0);
    for k in 0..4u64 {
        t.at(1299 + 700 * k, native_on(2, 48 + 5 * k as u8, 10 + k as i32));
    }
    t.at(3000, EventKind::PitchBend { channel: 2, value: 0.4 });
    t.param(4000, P::Mode, 1.0);
    for k in 0..6u64 {
        t.note(4000 + 300 * k, 2500, 3, 60 + 2 * k as u8, 0.6);
    }
    t.param(6000, P::Anchor, 0.0);
    t
}

#[test]
fn after_a_load_the_field_replays_from_the_first_tick_and_the_audio_from_the_second() {
    for (name, start, loaded) in [
        ("the patch it already holds", ParamValues::default(), ParamValues::default()),
        ("another seed and engine", ParamValues::default(), ParamValues::default().with(P::Seed, 31.0).with(P::Injection, 0.9)),
        (
            "a frozen patch thawed by the load",
            ParamValues::default().with(P::Freeze, 1.0).with(P::Seed, 5.0),
            ParamValues::default().with(P::Seed, 6.0),
        ),
    ] {
        // A long, dirty history, ending at an arbitrary sample with nothing sounding and the bends at rest.
        let phase = 300usize;
        let at = 14 * TICK + phase;
        let mut e = engine(FS, &start);
        let mut history = Timeline::new();
        for k in 0..12u64 {
            history.param(k * 400, P::Mode, (k % 3) as f64);
            history.note(k * 400 + 3, 3000, (k % 4) as u8, 30 + 4 * k as u8, 0.9);
        }
        history.at(500, EventKind::PitchBend { channel: 1, value: 0.8 }).at(5000, EventKind::NoteChoke { addr: NoteAddr::ALL });
        for c in 0..4 {
            history.at(5000, EventKind::ResetControllers { channel: c });
        }
        history.param(5000, P::Mode, start.get(P::Mode));
        // A last note whose injection is still pending at the load.
        history.at(at as u64 - 10, native_on(5, 100, 99)).at(at as u64 - 5, EventKind::NoteChoke { addr: NoteAddr::ALL });
        let (_, log) = render_with_restores(&mut e, &mut history, at, &[512], &[]);
        assert!(log.last.steals > 0 && e.field().pending().any() != start.frozen(), "{name}: the history was a busy one");
        assert!(e.controls_settled() && !e.bank().is_sounding() && *e.values() == start, "{name}: and it has come to rest");
        e.restore(&loaded);
        let frames = 12_000usize;
        let (a, _) = render_with_restores(&mut e, &mut after_the_load(), frames, &[512], &[]);
        // The reference never had a history: prepared with the loaded patch, run to the same clock phase.
        let mut fresh = engine(FS, &loaded);
        let mut after = Timeline::new();
        for (t, kind) in after_the_load().events().to_vec() {
            after.at(phase as u64 + t, kind);
        }
        let (b, _) = render_with_restores(&mut fresh, &mut after, phase + frames, &[512], &[]);
        assert!(same_field(&e, &fresh), "{name}: the fields agree at the end");
        assert_eq!(e.field().steps(), fresh.field().steps(), "{name}");
        let b = Stereo { l: b.l[phase..].to_vec(), r: b.r[phase..].to_vec() };
        // The reseed is on the first tick after the load (sample 499 from it), and the readout of
        // the old field is faded out over the tick interval that follows: from the second tick
        // (sample 1299) every sample is the new engine's, including the Scan note held since sample 100.
        let second_tick = 2 * TICK - phase - 1;
        let differs = (0..frames).filter(|i| a.l[*i].to_bits() != b.l[*i].to_bits() || a.r[*i].to_bits() != b.r[*i].to_bits());
        let last = differs.clone().next_back();
        assert!(last.is_some_and(|i| i < second_tick), "{name}: the audio differs at sample {last:?} after the load");
        assert!(differs.count() > 100, "{name}: before that the old field is what sounds");
        assert!(b.peak() > 0.01);
    }
    // Sample by sample for the field: after the same number of samples from the load, the same cells.
    let (phase, v) = (300usize, ParamValues::default());
    let mut e = engine(FS, &v);
    play(&mut e, &[(0, midi_on(0, 20)), (1000, midi_on(0, 110)), (3000, EventKind::NoteChoke { addr: NoteAddr::ALL })], 6 * TICK + phase);
    e.restore(&v);
    let mut fresh = engine(FS, &v);
    run(&mut fresh, phase);
    let notes = [(40u32, midi_on(0, 64)), (450, midi_on(1, 30))];
    for (i, len) in [TICK - phase - 1, 1, 1, TICK - 2, 1, 1, 5 * TICK].into_iter().enumerate() {
        let events = if i == 0 { &notes[..] } else { &[] };
        play(&mut e, events, len);
        play(&mut fresh, events, len);
        assert_eq!(same_field(&e, &fresh), i > 0, "step {i}: equal from the reseed tick on, and not before");
    }
}

#[test]
fn a_load_keeps_the_sounding_notes_and_crossfades_their_readout() {
    let first = ParamValues::default().with(P::Attack, 2.0).with(P::Decay, 2.0).with(P::Sustain, 1.0);
    let at = 7 * TICK + 300;
    let playing = || {
        let mut e = engine(FS, &first);
        let out = play(
            &mut e,
            &[
                (0, midi_on(0, 57)),
                (0, EventKind::Sustain { channel: 0, down: true }),
                (0, EventKind::PitchBend { channel: 0, value: 0.5 }),
                (10, param(P::Mode, 2.0)),
                (10, native_on(1, 45, 8)),
                (20, param(P::Mode, 0.0)),
            ],
            at,
        );
        (e, out)
    };
    // The same patch again: no control moves, so everything that changes is the field.
    let (mut e, _) = playing();
    let (mut plain, _) = playing();
    let snapshot = |e: &Engine| -> Vec<_> {
        e.bank().voices[..2].iter().map(|v| (v.mode, v.phase(), v.serial, v.key, v.env.stage(), *v.resonators())).collect()
    };
    let voices = snapshot(&e);
    e.restore(&first);
    assert_eq!(snapshot(&e), voices, "engine, phase, serial, envelope and resonators of each sounding note are untouched");
    assert_eq!((voices[0].0, voices[1].0, voices[0].4), (Mode::Scan, Mode::Colony, Stage::Sustain));
    assert!(e.bank().sustain_down(0) && e.active_voices() == 2 && e.bank().held_notes() == 2);
    let (with, without) = (run(&mut e, 3000), run(&mut plain, 3000));
    // Up to the reseed tick the audio is the audio without the load. On the tick's own sample
    // the ramp to the new readout stands at 0, so that sample is still the old one: the first
    // difference is one sample later, and it is a small one.
    let reseed = TICK - 300 - 1;
    let first_difference = (0..3000).find(|i| with.l[*i].to_bits() != without.l[*i].to_bits());
    assert_eq!(first_difference, Some(reseed + 1), "a crossfade starts on the sample after the reseed tick");
    let step = |x: &Stereo, i: usize| (x.l[i + 1] - x.l[i]).abs();
    let usual = (0..reseed).map(|i| step(&with, i)).fold(0.0f32, f32::max);
    let across = (reseed..reseed + TICK + 2).map(|i| step(&with, i)).fold(0.0f32, f32::max);
    assert!(across <= 1.5 * usual, "a jump of {across} while the readouts crossfade (the usual step is {usual})");
    assert_eq!(snapshot(&e)[0].0, Mode::Scan);
    assert!(e.active_voices() == 2 && with.peak() > 0.01 && !same_field(&e, &plain));

    // Another patch: in place as one generation; the notes keep their engines; the next note is the new patch's.
    let loaded =
        ParamValues::default().with(P::Mode, 1.0).with(P::OutputDb, 0.0).with(P::Sustain, 1.0).with(P::Seed, 9.0).with(P::Anchor, 1.0);
    let (mut e, before) = playing();
    load(&mut e, &PluginState::new(loaded).to_bytes()).unwrap();
    assert_eq!(*e.values(), loaded, "the whole patch is in place at once");
    assert_eq!(snapshot(&e), voices);
    let later = run(&mut e, 24_000);
    let jump = (later.l[0] - before.l[at - 1]).abs();
    let usual = (at - 200..at - 1).map(|i| step(&before, i)).fold(0.0f32, f32::max);
    assert!(jump < 1.5 * usual, "a step of {jump} at the load (usual sample-to-sample step {usual})");
    assert!(e.controls_settled() && e.smoothed(P::OutputDb) == 1.0 && e.smoothed(P::Anchor) == 1.0);
    play(&mut e, &[(0, midi_on(2, 60))], 64);
    let modes: Vec<Mode> = e.bank().voices[..3].iter().map(|v| v.mode).collect();
    assert_eq!(modes, vec![Mode::Scan, Mode::Colony, Mode::Spectrum]);
    assert_eq!((e.active_voices(), e.field().seed()), (3, 9));
}

#[test]
fn a_load_discards_the_injections_before_it_and_keeps_the_ones_after_it() {
    let v = ParamValues::default();
    let at = 3 * TICK + 300;
    let before_load = |late_note: bool| {
        let mut e = engine(FS, &v);
        run(&mut e, at - 10);
        let note = [(0u32, midi_on(0, 60))];
        play(&mut e, if late_note { &note } else { &[] }, 10);
        e
    };
    // A note ten samples before the load: its injection is still pending.
    let mut e = before_load(true);
    assert!(e.field().pending().any());
    e.restore(&v);
    assert!(!e.field().pending().any(), "the pending injection belonged to the field that is being replaced");
    // A note five samples after the load is kept for the new field.
    play(&mut e, &[(5, midi_on(1, 72))], TICK);
    let mut fresh = engine(FS, &v);
    run(&mut fresh, 300);
    play(&mut fresh, &[(5, midi_on(1, 72))], TICK);
    assert!(same_field(&e, &fresh), "the new field carries the note after the load, and only that one");
    let mut without = engine(FS, &v);
    run(&mut without, 300 + TICK);
    assert!(!same_field(&e, &without));
    // Load, then a Seed event, then a note, all before one tick: the document is committed
    // first, the Seed discards again and names the field, the note after it survives.
    let mut e = before_load(true);
    e.restore(&v.with(P::Seed, 50.0));
    play(&mut e, &[(3, midi_on(0, 40)), (4, param(P::Seed, 51.0)), (4, midi_on(1, 72))], TICK);
    let mut fresh = engine(FS, &v.with(P::Seed, 51.0));
    run(&mut fresh, 300);
    play(&mut fresh, &[(4, midi_on(1, 72))], TICK);
    assert!(e.field().seed() == 51 && same_field(&e, &fresh));
    // A load into a frozen patch: the seed field is written on the tick, and then nothing moves.
    let mut e = before_load(true);
    e.restore(&v.with(P::Freeze, 1.0).with(P::Seed, 70.0));
    play(&mut e, &[(5, midi_on(1, 72))], 4 * TICK);
    assert!(same_field(&e, &engine(FS, &v.with(P::Seed, 70.0))), "frozen: the untouched seed field of the document");
    assert_eq!((e.field().steps(), e.field().seed(), e.active_voices()), (0, 70, 2));
}

// -------------------------------------------------- loads, automation, transport

#[test]
fn the_mailbox_delivers_whole_patches_latest_first_and_settles_what_was_not_taken() {
    let mailbox = RestoreMailbox::default();
    let mut seen = 0u32;
    assert!(mailbox.take(&mut seen).is_none(), "nothing was posted");
    let (a, b, c) = (sample().params, ParamValues::default().with(P::Seed, 1.0), ParamValues::default().with(P::Seed, 2.0));
    mailbox.post(&a, 1);
    assert_eq!(mailbox.take(&mut seen), Some((a, 1)));
    assert!(mailbox.take(&mut seen).is_none(), "delivered once");
    // Two loads between two audio blocks: the later one is the patch; the earlier one is never seen.
    mailbox.post(&b, 2);
    mailbox.post(&c, 3);
    assert_eq!(mailbox.take(&mut seen), Some((c, 3)));
    assert!(mailbox.take(&mut seen).is_none());
    // Every bit of every value crosses.
    let mut rng = Rng(3);
    for tag in 0..200 {
        let p = random_patch(&mut rng);
        mailbox.post(&p, tag);
        let (got, got_tag) = mailbox.take(&mut seen).unwrap();
        assert!(got.0.iter().zip(p.0.iter()).all(|(x, y)| x.to_bits() == y.to_bits()) && got_tag == tag);
    }
    // Activation: the patch was read from the shared values, so what is in the mailbox is not applied again.
    mailbox.post(&a, 7);
    let mut activated = 0u32;
    mailbox.skip(&mut activated);
    assert!(mailbox.take(&mut activated).is_none());
    assert_eq!(mailbox.take(&mut seen), Some((a, 7)), "another reader's view is its own");

    // Deactivation with a load that no audio block took: automation written during the last
    // block landed on the shared values after the load. The load wins.
    let shared = SharedParams::new(&a);
    mailbox.post(&b, 8);
    shared.set_all(&b);
    shared.set(P::Width, 0.99);
    shared.set(P::Seed, 1234.0);
    assert!(settle_untaken_restore(&mailbox, &shared, &mut seen));
    assert_eq!(shared.snapshot(), b, "the untaken load is the patch again");
    assert!(!settle_untaken_restore(&mailbox, &shared, &mut seen), "settled once");
    assert!(mailbox.take(&mut seen).is_none(), "and marked as taken: the next activation does not apply it twice");
    // With nothing untaken the shared values are left alone.
    shared.set(P::Width, 0.5);
    assert!(!settle_untaken_restore(&mailbox, &shared, &mut seen));
    assert_eq!(shared.get(P::Width), 0.5);

    // A reader racing a writer never sees a mixture of two documents, and the tag is its document's.
    let mailbox = Arc::new(RestoreMailbox::default());
    let patches: Arc<Vec<ParamValues>> = Arc::new((0..8).map(|_| random_patch(&mut rng)).collect());
    let enough = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let writer = {
        let (mailbox, patches, enough) = (mailbox.clone(), patches.clone(), enough.clone());
        std::thread::spawn(move || {
            let mut posted = 0u32;
            // Until the reader has seen plenty, and in any case not for ever.
            while posted < 4_000_000 && !(enough.load(std::sync::atomic::Ordering::Relaxed) && posted > 1000) {
                mailbox.post(&patches[posted as usize % patches.len()], posted);
                posted += 1;
                // A host loads states now and then, not in a tight loop: leave the reader a gap.
                for _ in 0..(posted % 64) {
                    std::hint::spin_loop();
                }
            }
            posted
        })
    };
    let (mut seen, mut taken, mut last_tag) = (0u32, 0u32, None);
    while !writer.is_finished() {
        if let Some((v, tag)) = mailbox.take(&mut seen) {
            let want = &patches[tag as usize % patches.len()];
            assert!(v.0.iter().zip(want.0.iter()).all(|(x, y)| x.to_bits() == y.to_bits()), "a torn patch under tag {tag}");
            assert!(last_tag.is_none_or(|l| tag > l), "an older load after a newer one");
            last_tag = Some(tag);
            taken += 1;
            if taken >= 2000 {
                enough.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }
    let posted = writer.join().unwrap();
    assert_eq!(mailbox.take(&mut seen).map(|(_, tag)| tag).or(last_tag), Some(posted - 1), "the last load is the one that stands");
    println!("{taken} loads taken whole while {posted} were posted");
    assert!(taken >= 100, "the reader and the writer did not overlap: {taken} of {posted}");
}

/// One audio block of an adapter, as `rt` documents the protocol: take a
/// restore (it starts a new generation), then apply the queued edits of the
/// current generation; an edit of an older generation is superseded, one of
/// a newer generation waits for its restore.
fn audio_block(e: &mut Engine, mailbox: &RestoreMailbox, queue: &EditQueue, seen: &mut u32, epoch: &mut u8) -> (u32, u32) {
    if let Some((patch, tag)) = mailbox.take(seen) {
        e.restore(&patch);
        *epoch = edit_epoch(tag);
    }
    let (mut applied, mut superseded) = (0, 0);
    while let Some(edit) = queue.peek() {
        match edit_age(edit.epoch, *epoch) {
            EditAge::Ahead => break,
            EditAge::Stale => superseded += 1,
            EditAge::Current => {
                if edit.kind == EditKind::Value {
                    e.set_param(edit.id, edit.value);
                }
                applied += 1;
            }
        }
        queue.pop();
    }
    run(e, 64);
    (applied, superseded)
}

#[test]
fn a_load_supersedes_older_edits_and_later_edits_win() {
    // The generation arithmetic, across the wrap, for every pair.
    assert_eq!(EDIT_EPOCHS, 64);
    for current in 0..64u8 {
        for ahead in 0..64u8 {
            let event = (current + ahead) % 64;
            let want = match ahead {
                0 => EditAge::Current,
                1..=31 => EditAge::Ahead,
                _ => EditAge::Stale,
            };
            assert_eq!(edit_age(event, current), want, "edit of generation {event} against {current}");
        }
    }
    assert_eq!((edit_epoch(0), edit_epoch(63), edit_epoch(64), edit_epoch(200)), (0, 63, 0, 8));

    let value = |id: P, v: f64, restores: u32| EditEvent { kind: EditKind::Value, id, value: v, epoch: edit_epoch(restores) };
    let (mailbox, queue) = (RestoreMailbox::default(), EditQueue::new(64));
    let (mut seen, mut epoch) = (0u32, 0u8);
    let mut e = engine(FS, &ParamValues::default());
    let loaded = ParamValues::default().with(P::Width, 0.9).with(P::Seed, 40.0).with(P::Feed, 0.02);
    // The user turns Width, then loads a state, then turns Feed: all before one audio block.
    assert!(queue.push(value(P::Width, 0.1, 0)));
    assert!(queue.push(EditEvent { kind: EditKind::Begin, id: P::Anchor, value: 0.0, epoch: 0 }));
    mailbox.post(&loaded, 1);
    assert!(queue.push(value(P::Feed, 0.07, 1)));
    assert_eq!(audio_block(&mut e, &mailbox, &queue, &mut seen, &mut epoch), (1, 2));
    assert_eq!(*e.values(), loaded.with(P::Feed, 0.07), "the load replaced the older edit; the edit after the load stands");
    assert!(e.reseed_pending() && queue.is_empty());
    // An edit made after a load the audio thread has not taken yet waits for that load.
    assert!(queue.push(value(P::Width, 0.33, 2)));
    assert_eq!(audio_block(&mut e, &mailbox, &queue, &mut seen, &mut epoch), (0, 0));
    assert_eq!(e.values().get(P::Width), 0.9, "the edit of the next generation is not applied to this one");
    assert_eq!(queue.peek().map(|edit| (edit.id, edit.value, edit.epoch)), Some((P::Width, 0.33, 2)), "it is still queued, whole");
    let second = ParamValues::default().with(P::Mode, 2.0);
    mailbox.post(&second, 2);
    assert_eq!(audio_block(&mut e, &mailbox, &queue, &mut seen, &mut epoch), (1, 0));
    assert_eq!(*e.values(), second.with(P::Width, 0.33));
    // Two loads and an edit in between, before one block: only the last load and what follows it.
    assert!(queue.push(value(P::Kill, 0.05, 2)));
    mailbox.post(&loaded, 3);
    assert!(queue.push(value(P::Kill, 0.07, 3)));
    mailbox.post(&second, 4);
    assert!(queue.push(value(P::Anchor, 0.77, 4)));
    assert_eq!(audio_block(&mut e, &mailbox, &queue, &mut seen, &mut epoch), (1, 2));
    assert_eq!(*e.values(), second.with(P::Anchor, 0.77));
    // The generation tag wraps after 64 loads and still orders its neighbours.
    for restores in 5..200u32 {
        assert!(queue.push(value(P::Width, 0.25, restores - 1)));
        mailbox.post(&loaded, restores);
        assert!(queue.push(value(P::Width, restores as f64 / 200.0, restores)));
        assert_eq!(audio_block(&mut e, &mailbox, &queue, &mut seen, &mut epoch), (1, 1), "load {restores}");
        assert_eq!(*e.values(), loaded.with(P::Width, restores as f64 / 200.0), "load {restores}");
    }
    // An invalid document never reaches the mailbox: nothing changes anywhere.
    let before = *e.values();
    let broken = DEFAULT_DOCUMENT.replace("\"seed\": 2026", "\"seed\": 2026.5");
    if let Ok(state) = PluginState::from_bytes(broken.as_bytes()) {
        mailbox.post(&state.params, 200);
    }
    assert_eq!(audio_block(&mut e, &mailbox, &queue, &mut seen, &mut epoch), (0, 0));
    assert_eq!(*e.values(), before);
}

#[test]
fn instances_share_nothing() {
    let mut rng = Rng(12);
    let frames = 30_000usize;
    let performance = |seed: u64| -> Timeline {
        let mut rng = Rng(seed);
        let mut t = Timeline::new();
        for k in 0..400u64 {
            t.at(k * 71, support::random_event(&mut rng));
        }
        t
    };
    let patches: Vec<ParamValues> = (0..4).map(|_| random_patch(&mut rng).with(P::Freeze, 0.0)).collect();
    // Each one alone.
    let alone: Vec<(Stereo, Vec<u64>)> = patches
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let mut e = engine(FS, v);
            let (out, _) = render_with_restores(&mut e, &mut performance(i as u64), frames, &[256], &[(9000, patches[(i + 1) % 4])]);
            (out, field_bits(&e))
        })
        .collect();
    assert!(alone.iter().any(|(out, _)| out.peak() > 0.001));
    assert!(alone[0].1 != alone[1].1, "different patches grow different fields");
    // All four interleaved call by call, with block sizes that differ from instance to instance.
    let mut engines: Vec<Engine> = patches.iter().map(|v| engine(FS, v)).collect();
    let mut timelines: Vec<Timeline> = (0..4).map(|i| performance(i as u64)).collect();
    let mut outs: Vec<Stereo> = (0..4).map(|_| Stereo::silence(frames)).collect();
    let mut pos = [0usize; 4];
    let sizes = [[256usize, 256], [1, 511], [64, 1000], [333, 7]];
    let mut round = 0;
    while pos.iter().any(|p| *p < frames) {
        for i in 0..4 {
            if pos[i] >= frames {
                continue;
            }
            let mut len = sizes[i][round % 2].min(frames - pos[i]);
            if pos[i] < 9000 {
                len = len.min(9000 - pos[i]);
            } else if pos[i] == 9000 {
                // (Applied once: the position moves on in this same pass.)
                engines[i].restore(&patches[(i + 1) % 4]);
            }
            let events: Vec<(u32, EventKind)> = timelines[i]
                .events()
                .iter()
                .filter(|(at, _)| (*at as usize) >= pos[i] && (*at as usize) < pos[i] + len)
                .map(|(at, kind)| ((*at as usize - pos[i]) as u32, *kind))
                .collect();
            let block = play(&mut engines[i], &events, len);
            outs[i].l[pos[i]..pos[i] + len].copy_from_slice(&block.l);
            outs[i].r[pos[i]..pos[i] + len].copy_from_slice(&block.r);
            pos[i] += len;
        }
        round += 1;
    }
    for i in 0..4 {
        assert!(outs[i].bit_equal(&alone[i].0), "instance {i} heard another instance");
        assert!(field_bits(&engines[i]) == alone[i].1, "instance {i}'s field was touched by another instance");
    }
    // A rejected call, a reset and a load on one instance leave its twin alone.
    let (mut a, mut b) = (engine(FS, &patches[0]), engine(FS, &patches[0]));
    let note = [(0u32, midi_on(0, 60))];
    play(&mut a, &note, 512);
    play(&mut b, &note, 512);
    a.reset();
    a.restore(&patches[1]);
    assert_eq!((a.active_voices(), b.active_voices(), *b.values()), (0, 1, patches[0]));
    let mut twin = engine(FS, &patches[0]);
    play(&mut twin, &note, 512);
    assert!(run(&mut b, 4000).bit_equal(&run(&mut twin, 4000)) && same_field(&b, &twin));
}

/// Version 1 (27 parameters) is still read, strictly: exactly its keys, and
/// the parameters it did not have at their defaults, which is the sound it
/// had (ADR 0006). It is never written.
#[test]
fn version_1_documents_load_with_the_motion_parameters_at_their_defaults() {
    let state = PluginState::from_bytes(V1_DOCUMENT.as_bytes()).expect("a version 1 state loads");
    assert_eq!(state, PluginState::default());
    assert_eq!(state.to_bytes(), DEFAULT_DOCUMENT.as_bytes(), "and is written as version 3");
    // Awkward values in the 27 survive bit for bit; the other thirteen are defaults.
    let awkward = sample().params;
    let mut text = String::from_utf8(PluginState::new(awkward).to_bytes()).unwrap().replace("\"version\": 3", "\"version\": 1");
    let cut = text.find(",\n    \"motion_rate\"").unwrap();
    text.replace_range(cut..text.rfind("\n  }").unwrap(), "");
    let back = PluginState::from_bytes(text.as_bytes()).expect("a cut-down version 1 document");
    for d in DESCRIPTORS.iter() {
        let want = if d.id.index() < 27 { awkward.get(d.id) } else { d.default };
        assert_eq!(back.params.get(d.id).to_bits(), want.to_bits(), "{}", d.key);
    }
    let mut witness = Witness::new();
    // A version 1 document with a key it never had, or without one it had, is refused whole.
    let extra = V1_DOCUMENT.replace("\"output_db\": -6.0", "\"output_db\": -6.0,\n    \"scan_orbit\": 0.5");
    assert_eq!(witness.refuses(extra.as_bytes()), StateError::UnknownKey("params.scan_orbit".into()));
    let short = V1_DOCUMENT.replace("    \"velocity\": 0.8,\n", "");
    assert_eq!(witness.refuses(short.as_bytes()), StateError::MissingKey("params.velocity".into()));
    // A document of the current version must have every parameter.
    let missing = DEFAULT_DOCUMENT.replace("    \"probe_cross\": 0.0,\n", "");
    assert_eq!(witness.refuses(missing.as_bytes()), StateError::MissingKey("params.probe_cross".into()));
    // The same for presets.
    let preset = Preset { name: "Old".into(), description: String::new(), params: ParamValues::default() };
    let v2 = String::from_utf8(preset.to_bytes()).unwrap();
    let cut = v2.find(",\n    \"motion_rate\"").unwrap();
    let mut v1 = v2.replace("\"version\": 3", "\"version\": 1");
    v1.replace_range(cut..v1.rfind("\n  }").unwrap(), "");
    assert_eq!(Preset::from_bytes(v1.as_bytes()).expect("a version 1 preset loads"), preset);
}

/// Version 2 (40 parameters, ADR 0006) is still read, strictly: exactly its
/// keys, and World off, which is the sound it had (ADR 0009). It is never
/// written.
#[test]
fn version_2_documents_load_with_the_world_off() {
    // The default state exactly as version 2 wrote it.
    let v2_default = DEFAULT_DOCUMENT.replace("\"version\": 3", "\"version\": 2").replace(",\n    \"world\": 0", "");
    assert!(v2_default.ends_with("    \"disturb_rate\": 0.0\n  }\n}\n") && !v2_default.contains("world"));
    let state = PluginState::from_bytes(v2_default.as_bytes()).expect("a version 2 state loads");
    assert_eq!(state, PluginState::default());
    assert_eq!(state.params.world(), 0);
    assert_eq!(state.to_bytes(), DEFAULT_DOCUMENT.as_bytes(), "and is written as version 3");
    // Awkward values in the forty survive bit for bit; World is off whatever the patch.
    let awkward = sample().params;
    assert_ne!(awkward.world(), 0, "the sample patch has a world, so its absence below is the reader's doing");
    let mut text = String::from_utf8(PluginState::new(awkward).to_bytes()).unwrap().replace("\"version\": 3", "\"version\": 2");
    let cut = text.find(",\n    \"world\"").unwrap();
    text.replace_range(cut..text.rfind("\n  }").unwrap(), "");
    let back = PluginState::from_bytes(text.as_bytes()).expect("a cut-down version 2 document");
    for d in DESCRIPTORS.iter() {
        let want = if d.id.index() < 40 { awkward.get(d.id) } else { d.default };
        assert_eq!(back.params.get(d.id).to_bits(), want.to_bits(), "{}", d.key);
    }
    let mut witness = Witness::new();
    // A version 2 document with the key it never had, or without one it had, is refused whole.
    let extra = v2_default.replace("\"disturb_rate\": 0.0", "\"disturb_rate\": 0.0,\n    \"world\": 1");
    assert_eq!(witness.refuses(extra.as_bytes()), StateError::UnknownKey("params.world".into()));
    let short = v2_default.replace("    \"probe_cross\": 0.0,\n", "");
    assert_eq!(witness.refuses(short.as_bytes()), StateError::MissingKey("params.probe_cross".into()));
    // A version 3 document without World is refused, and so are versions this build does not know.
    let missing = DEFAULT_DOCUMENT.replace(",\n    \"world\": 0", "");
    assert_eq!(witness.refuses(missing.as_bytes()), StateError::MissingKey("params.world".into()));
    for version in ["0", "4", "2.0", "\"2\""] {
        let doc = v2_default.replace("\"version\": 2", &format!("\"version\": {version}"));
        assert_eq!(witness.refuses(doc.as_bytes()), StateError::UnsupportedVersion, "version {version}");
    }
    // The same for presets.
    let preset = Preset { name: "Older".into(), description: String::new(), params: ParamValues::default() };
    let v3 = String::from_utf8(preset.to_bytes()).unwrap();
    let v2 = v3.replace("\"version\": 3", "\"version\": 2").replace(",\n    \"world\": 0", "");
    assert_eq!(Preset::from_bytes(v2.as_bytes()).expect("a version 2 preset loads"), preset);
    // A world survives the round trip of the current version, in a state and in a preset.
    for world in 1..=10usize {
        let patch = ParamValues::default().with(P::World, world as f64);
        assert_eq!(PluginState::from_bytes(&PluginState::new(patch).to_bytes()).unwrap().params.world(), world);
        let preset = Preset { name: "W".into(), description: String::new(), params: patch };
        assert_eq!(Preset::from_bytes(&preset.to_bytes()).unwrap().params.world(), world);
    }
    let bad = DEFAULT_DOCUMENT.replace("\"world\": 0", "\"world\": 11");
    assert_eq!(witness.refuses(bad.as_bytes()), StateError::BadValue("params.world".into()));
    let fractional = DEFAULT_DOCUMENT.replace("\"world\": 0", "\"world\": 1.5");
    assert_eq!(witness.refuses(fractional.as_bytes()), StateError::BadValue("params.world".into()));
}
