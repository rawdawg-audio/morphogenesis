//! The listening set (MOR-11): for every factory preset a fixed set of dry
//! renders by the production engine (single notes low to high, a chord, a
//! sustained note, a repeated key, the same timelines with the injection
//! off, the field frozen, a reseed and a state load in mid-note, a long
//! drone), a picture of the field at the start, the middle and the end of
//! every render, and a manifest of patches, timelines, field statistics,
//! levels, counters and hashes.
//!
//! The files are for people to listen to. The numbers in the manifest say
//! that the files are finite, bounded and how they differ from each other;
//! they say nothing about whether the instrument sounds good.

use crate::png::{Canvas, Q_RANGE, V_RANGE};
use crate::scenario::{self, Rendered, Scenario, Snapshot};
use crate::{parallel, patch_diff, sha256_file, write_wav, Args, Res};
use mor_core::analysis::{db, features, hann, spectrum, Features, Stereo};
use mor_core::engine::release_tail_frames;
use mor_core::field::N;
use mor_core::params::{Mode, ParamId as P, ParamValues, DESCRIPTORS};
use mor_core::presets::{DIAGNOSTIC, FACTORY};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const RATE: f64 = 48_000.0;
/// Octave bands of the spectral profile: centre frequencies in hertz.
const BANDS: [f64; 10] = [31.5, 63.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];
/// Time slices of the level profile.
const SLICES: usize = 8;
/// The keys of the single-note renders: C2, A3, A4, C6.
const KEYS: [u8; 4] = [36, 57, 69, 84];
/// Nominal seconds of the long drone.
const DRONE_SECONDS: f64 = 32.0;
/// Where in the hold of `sustain` the reseed and the state load happen.
const MID_NOTE: f64 = 0.4;

/// Measurements of one rendered file.
pub struct Measured {
    pub seconds: f64,
    pub peak: f64,
    pub peak_db: f64,
    pub rms_db: f64,
    /// Side energy relative to mid energy, in dB (-120 for mono).
    pub width_db: f64,
    /// Energy per octave band relative to the total, in dB (floored at -80).
    pub bands: [f64; 10],
    /// RMS per eighth of the file relative to the loudest eighth, in dB (floored at -80).
    pub slices: [f64; SLICES],
    /// Level and tone of the part where keys are held (after its first quarter).
    pub held: Features,
    /// The A-weighted level of the loudest second of the file, in dBFS.
    pub loudest_dba: f64,
}

pub fn measure(audio: &Stereo, released_at: usize) -> Measured {
    let mono = audio.mono();
    let n = 1 << 14;
    let window = hann(n);
    let mut power = vec![0.0f64; n / 2 + 1];
    let mut start = 0;
    while start + n <= mono.len() {
        for (p, v) in power.iter_mut().zip(spectrum(&mono[start..start + n], &window)) {
            *p += v * v;
        }
        start += n / 2;
    }
    let bin = RATE / n as f64;
    let total: f64 = power.iter().skip(1).sum::<f64>().max(1e-30);
    let mut bands = [-80.0; 10];
    for (b, centre) in BANDS.iter().enumerate() {
        let (lo, hi) = (centre / 2f64.sqrt(), centre * 2f64.sqrt());
        let e: f64 = power.iter().enumerate().filter(|(k, _)| (*k as f64 * bin) >= lo && (*k as f64 * bin) < hi).map(|(_, p)| *p).sum();
        bands[b] = (10.0 * (e / total).max(1e-8).log10()).max(-80.0);
    }
    let side: f64 = audio.l.iter().zip(audio.r.iter()).map(|(a, b)| ((a - b) as f64 * 0.5).powi(2)).sum();
    let mid: f64 = mono.iter().map(|v| v * v).sum::<f64>().max(1e-30);
    let mut slices = [-80.0; SLICES];
    let len = (mono.len() / SLICES).max(1);
    let rms: Vec<f64> = (0..SLICES)
        .map(|i| {
            let part = &mono[(i * len).min(mono.len())..((i + 1) * len).min(mono.len())];
            (part.iter().map(|v| v * v).sum::<f64>() / part.len().max(1) as f64).sqrt()
        })
        .collect();
    let loudest = rms.iter().cloned().fold(1e-30, f64::max);
    for i in 0..SLICES {
        slices[i] = db(rms[i] / loudest).max(-80.0);
    }
    let to = released_at.min(audio.len());
    let from = to / 4;
    let part = |from: usize, to: usize| Stereo { l: audio.l[from..to].to_vec(), r: audio.r[from..to].to_vec() };
    // The loudest second, so that struck and decaying sounds are judged where they sound.
    let second = RATE as usize;
    let loudest_dba = if audio.len() >= second {
        (0..=audio.len() - second)
            .step_by(second / 4)
            .map(|k| part(k, k + second))
            .filter(|p| p.peak() > 0.0)
            .map(|p| features(&p, RATE, 8192).a_weighted_db)
            .fold(-300.0, f64::max)
    } else {
        -300.0
    };
    Measured {
        seconds: audio.len() as f64 / RATE,
        peak: audio.peak() as f64,
        peak_db: db(audio.peak() as f64),
        rms_db: db(audio.rms()),
        width_db: if side == 0.0 { -120.0 } else { (10.0 * (side / mid).log10()).max(-120.0) },
        bands,
        slices,
        held: features(&part(from, to), RATE, 8192),
        loudest_dba,
    }
}

/// How different two renders are: the RMS difference, in dB, of their ten
/// octave-band levels, their eight time-slice levels, their stereo width
/// and the share of power away from the strongest line. Zero for identical
/// files. (Attractor's measure, unchanged.)
pub fn distance(a: &Measured, b: &Measured) -> f64 {
    let spectral: f64 = a.bands.iter().zip(b.bands.iter()).map(|(x, y)| (x - y).powi(2)).sum();
    let temporal: f64 = a.slices.iter().zip(b.slices.iter()).map(|(x, y)| (x - y).powi(2)).sum();
    let width = (a.width_db.max(-60.0) - b.width_db.max(-60.0)).powi(2);
    let away = |m: &Measured| (10.0 * (1.0 - m.held.dominant_share).max(1e-6).log10()).max(-60.0);
    let sidebands = (away(a) - away(b)).powi(2);
    ((spectral + temporal + width + sidebands) / (a.bands.len() + a.slices.len() + 2) as f64).sqrt()
}

fn slug(preset: &str) -> String {
    let s: String = preset.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let mut out = String::new();
    for c in s.trim_matches('-').chars() {
        if c != '-' || !out.ends_with('-') {
            out.push(c);
        }
    }
    out
}

/// One render to make.
struct Job {
    preset: String,
    engine: Mode,
    /// File tag: the timeline and the variant.
    tag: String,
    /// What differs from the preset in this render, in words.
    variant: String,
    values: ParamValues,
    scenario: Scenario,
    /// `false` for the renders that are only measured (the Pitch Anchor table).
    write: bool,
}

struct Entry {
    job: Job,
    file: String,
    picture: String,
    measured: Measured,
    hash: String,
    rendered: Rendered,
    violations: Vec<String>,
}

/// The field at the start, in the middle and at the end: `v` on top, `q` below.
fn field_strip(snapshots: &[Snapshot]) -> Canvas {
    let (scale, gap) = (2usize, 4usize);
    let side = N * scale;
    let mut canvas = Canvas::new(gap + snapshots.len() * (side + gap), 12 + 2 * (side + gap));
    for (i, s) in snapshots.iter().enumerate() {
        let x = gap + i * (side + gap);
        canvas.text(x, 3, &format!("T={:.0}", s.model_time), 1);
        canvas.field(x, 12, &s.v, V_RANGE, scale);
        canvas.field(x, 12 + side + gap, &s.q, Q_RANGE, scale);
    }
    canvas
}

fn render_job(out: &Path, job: &Job) -> Result<(Rendered, Measured, String, String, String, Vec<String>), String> {
    let tail = release_tail_frames(RATE);
    let rendered = scenario::render(&job.values, RATE, &job.scenario, tail, &[0, job.scenario.frames / 2])
        .map_err(|e| format!("{} / {}: {e}", job.preset, job.tag))?;
    let mut violations = Vec::new();
    if !rendered.ended {
        violations.push("the release did not end within the longest tail".to_owned());
    }
    if rendered.audio.peak() > mor_core::engine::CEILING {
        violations.push(format!("output above the ceiling (peak {})", rendered.audio.peak()));
    }
    if scenario::fault_count(&rendered.meter) != 0 {
        violations.push(format!("the engine reported a fault: {:?}", rendered.meter));
    }
    let measured = measure(&rendered.audio, job.scenario.released_at as usize);
    let (mut file, mut picture, mut hash) = (String::new(), String::new(), String::new());
    if job.write {
        file = format!("{}--{}.wav", slug(&job.preset), job.tag);
        picture = format!("{}--{}.png", slug(&job.preset), job.tag);
        let path = out.join(&file);
        write_wav(&path, &rendered.audio, RATE as u32).map_err(|e| e.to_string())?;
        hash = sha256_file(&path).map_err(|e| e.to_string())?;
        field_strip(&rendered.snapshots).write(&out.join(&picture)).map_err(|e| e.to_string())?;
    }
    // Only the pairs of the comparison table are kept in memory; the pictures are on disk.
    let mut rendered = rendered;
    if !["sustain", "repeat", "regions"].iter().any(|t| job.tag.starts_with(t)) {
        rendered.audio = Stereo::default();
    }
    for s in rendered.snapshots.iter_mut() {
        (s.v, s.q) = (Vec::new(), Vec::new());
    }
    Ok((rendered, measured, file, picture, hash, violations))
}

fn job(
    preset: &str,
    values: &ParamValues,
    tag: &str,
    variant: &str,
    scenario: Scenario,
    change: impl Fn(ParamValues) -> ParamValues,
) -> Job {
    let values = change(*values);
    Job {
        preset: preset.to_owned(),
        engine: values.mode(),
        tag: tag.to_owned(),
        variant: variant.to_owned(),
        values,
        scenario,
        write: true,
    }
}

/// `true` if the patch's field moves by itself: not frozen, a rate above zero.
fn evolving(values: &ParamValues) -> bool {
    !values.frozen() && values.get(P::Evolution) > 0.0
}

/// The renders of one preset.
fn jobs_for(preset: &str, values: &ParamValues, extras: bool) -> Res<Vec<Job>> {
    let same = |v: ParamValues| v;
    let mut jobs = Vec::new();
    for key in KEYS {
        jobs.push(job(preset, values, &format!("key{key}"), "", scenario::build(&format!("key{key}"), RATE, 5.0)?, same));
    }
    jobs.push(job(preset, values, "chord", "", scenario::build("chord", RATE, 8.0)?, same));
    let sustain = scenario::build("sustain", RATE, 10.0)?;
    let mid = (sustain.released_at as f64 * MID_NOTE) as u64;
    // A state load is applied at a call boundary; this one is cut there by the renderer.
    jobs.push(job(preset, values, "sustain", "", sustain.clone(), same));
    jobs.push(job(preset, values, "sustain-frozen", "freeze=1 from the start", sustain.clone(), |v| v.with(P::Freeze, 1.0)));
    let mut reseed = sustain.clone();
    let new_seed = (values.seed() as u32 + 1) % 65_536;
    reseed.timeline.param(mid, P::Seed, new_seed as f64);
    jobs.push(job(preset, values, "sustain-reseed", &format!("seed={new_seed} at frame {mid}, while the note sounds"), reseed, same));
    let mut load = sustain.clone();
    load.loads.push((mid, *values));
    jobs.push(job(
        preset,
        values,
        "sustain-stateload",
        &format!("the preset's own state loaded at frame {mid}, while the note sounds"),
        load,
        same,
    ));
    let repeat = scenario::build("repeat", RATE, 8.0)?;
    jobs.push(job(preset, values, "repeat", "", repeat.clone(), same));
    jobs.push(job(preset, values, "repeat-injection-0", "injection=0", repeat, |v| v.with(P::Injection, 0.0)));
    if evolving(values) {
        jobs.push(job(preset, values, "drone", "", scenario::build("drone", RATE, DRONE_SECONDS)?, same));
    }
    if extras {
        jobs.push(job(preset, values, "bend", "", scenario::build("bend", RATE, 6.0)?, same));
        jobs.push(job(preset, values, "pedal", "", scenario::build("pedal", RATE, 8.0)?, same));
        let regions = scenario::build("regions", RATE, 10.0)?;
        jobs.push(job(preset, values, "regions", "", regions.clone(), same));
        jobs.push(job(preset, values, "regions-injection-0", "injection=0", regions, |v| v.with(P::Injection, 0.0)));
    }
    // Measured only: the same single notes with the Pitch Anchor forced to 0 and to 1.
    for key in KEYS {
        for (anchor, tag) in [(0.0, "anchor0"), (1.0, "anchor1")] {
            let mut j = job(preset, values, &format!("key{key}-{tag}"), "", scenario::build(&format!("key{key}"), RATE, 5.0)?, |v| {
                v.with(P::Anchor, anchor)
            });
            j.write = false;
            jobs.push(j);
        }
    }
    Ok(jobs)
}

/// Level of the difference between two renders relative to the first, in
/// dB, and the first frame at which they differ (`None` if they are identical).
fn difference(a: &Stereo, b: &Stereo) -> (f64, Option<usize>) {
    let n = a.len().min(b.len());
    let first = (0..n).find(|i| a.l[*i] != b.l[*i] || a.r[*i] != b.r[*i]).or(if a.len() != b.len() { Some(n) } else { None });
    let mut sum = 0.0f64;
    for i in 0..a.len().max(b.len()) {
        let get = |x: &Stereo| if i < x.len() { (x.l[i] as f64, x.r[i] as f64) } else { (0.0, 0.0) };
        let ((al, ar), (bl, br)) = (get(a), get(b));
        sum += (al - bl).powi(2) + (ar - br).powi(2);
    }
    let rms = (sum / (2 * a.len().max(1)) as f64).sqrt();
    (if a.rms() > 0.0 { db(rms / a.rms()) } else { -300.0 }, first)
}

/// Smallest accepted distance between two factory presets on the chord.
pub const MIN_PRESET_DISTANCE_DB: f64 = 2.0;

fn dbfs(x: f64) -> String {
    if x <= -200.0 {
        "silent".to_owned()
    } else {
        format!("{x:.1}")
    }
}

pub fn run(args: &Args) -> Res<()> {
    let out = PathBuf::from(args.get("--out").unwrap_or("artifacts/listening"));
    std::fs::create_dir_all(&out)?;
    let started = std::time::Instant::now();
    // Bend, pedal and the two-region timeline for the first preset of each engine.
    let mut jobs = Vec::new();
    let mut seen_engine: Vec<Mode> = Vec::new();
    for preset in FACTORY.iter() {
        let first = !seen_engine.contains(&preset.mode());
        if first {
            seen_engine.push(preset.mode());
        }
        jobs.extend(jobs_for(preset.name, &preset.values(), first)?);
    }
    // The schema's default patch: what a new instance plays.
    let default_name = "Default patch";
    for name in ["note", "chord"] {
        jobs.push(job(
            default_name,
            &ParamValues::default(),
            name,
            "",
            scenario::build(name, RATE, if name == "note" { 5.0 } else { 8.0 })?,
            |v| v,
        ));
    }
    // The diagnostic patches (reference fixtures, not factory presets): a single note and a sustained one each.
    for d in DIAGNOSTIC.iter() {
        jobs.push(job(d.name, &d.values(), "key57", "", scenario::build("key57", RATE, 5.0)?, |v| v));
        jobs.push(job(d.name, &d.values(), "sustain", "", scenario::build("sustain", RATE, 10.0)?, |v| v));
    }
    // Seeded replay: the first preset's repeated key again, and with another seed.
    let replay = FACTORY.first().map(|p| {
        let seed = (p.values().seed() as u32 + 1) % 65_536;
        (p.name, seed)
    });
    if let Some((name, seed)) = replay {
        let values = FACTORY[0].values();
        let repeat = scenario::build("repeat", RATE, 8.0)?;
        jobs.push(job(name, &values, "repeat-again", "the same render a second time", repeat.clone(), |v| v));
        jobs.push(job(name, &values, &format!("repeat-seed-{seed}"), &format!("seed={seed}"), repeat, |v| v.with(P::Seed, seed as f64)));
    }
    let results = parallel(&jobs, |j| render_job(&out, j));
    let mut entries: Vec<Entry> = Vec::new();
    for (job, result) in jobs.into_iter().zip(results) {
        let (rendered, measured, file, picture, hash, violations) = result?;
        entries.push(Entry { job, file, picture, measured, hash, rendered, violations });
    }
    let find = |preset: &str, tag: &str| entries.iter().find(|e| e.job.preset == preset && e.job.tag == tag);
    let revision = crate::git_revision();
    let written: Vec<&Entry> = entries.iter().filter(|e| e.job.write).collect();

    let mut m = String::new();
    let _ = writeln!(m, "# Listening set\n");
    let _ = writeln!(
        m,
        "**These numbers are measurements, not listening results. Nobody has listened to these files.** They show that each\nfile is finite and below the ceiling, what the field did during it, and how the files differ from each other. Whether\nthe instrument is musical is for a person to judge (gate MOR-15, the checklist at the end). The preset descriptions\nstate design intent, not a listening impression.\n"
    );
    let _ = writeln!(
        m,
        "Generated by `cargo xtask listen --out {}` with the production engine (Morphogenesis {}, revision `{revision}`,\ntarget `{}`), {RATE} Hz, 32-bit float stereo, dry, no normalization, in {:.0} s. {} files for {} factory preset{} and the\ndefault patch. Every file runs on after its nominal length until nothing sounds, so it ends in exact silence.\n`manifest.json` next to the files holds the same data with every event of every file.\n",
        out.display(),
        mor_core::VERSION,
        env!("XTASK_TARGET"),
        started.elapsed().as_secs_f64(),
        written.len(),
        FACTORY.len(),
        if FACTORY.len() == 1 { "" } else { "s" },
    );
    let per_engine: Vec<String> =
        Mode::ALL.iter().map(|mode| format!("{} {}", FACTORY.iter().filter(|p| p.mode() == *mode).count(), mode.name())).collect();
    let _ = writeln!(
        m,
        "Factory presets by engine: {}. (MOR-11 asks for at least 18, at least 6 per engine; this file reports what\n`mor_core::presets::FACTORY` holds at this revision.)\n",
        per_engine.join(", ")
    );

    // Presets.
    let _ = writeln!(m, "## Presets\n");
    let _ = writeln!(m, "*Patch*: every parameter that differs from the schema default, plain units. Everything else is at its default.\n");
    let _ = writeln!(m, "| Preset | Engine | Seed | Patch | Description |\n|---|---|---:|---|---|");
    for p in FACTORY.iter() {
        let _ =
            writeln!(m, "| {} | {} | {} | `{}` | {} |", p.name, p.mode().name(), p.values().seed(), patch_diff(&p.values()), p.description);
    }
    let _ = writeln!(
        m,
        "| {default_name} | {} | {} | `{}` | The schema's defaults: what a new instance plays. Not a factory preset. |",
        ParamValues::default().mode().name(),
        ParamValues::default().seed(),
        patch_diff(&ParamValues::default())
    );

    let _ = writeln!(
        m,
        "\n### Diagnostic patches (not factory presets, not counted for MOR-11)\n\nReference fixtures of `mor_core::presets::DIAGNOSTIC`. Each is rendered on a single note (`key57`) and on `sustain` only; their\nfiles are in the file table under their own names. A diagnostic may be silent or go silent by design.\n\n| Diagnostic | Engine | Seed | Patch | Description |\n|---|---|---:|---|---|"
    );
    for p in DIAGNOSTIC.iter() {
        let _ =
            writeln!(m, "| {} | {} | {} | `{}` | {} |", p.name, p.mode().name(), p.values().seed(), patch_diff(&p.values()), p.description);
    }

    // Pitch Anchor.
    let _ = writeln!(m, "\n## How much of each preset is the field (Pitch Anchor)\n");
    let _ = writeln!(
        m,
        "The output of a voice is (1 − Anchor) · field-derived signal + Anchor · sine. For each preset the same single note was\nrendered three times: as set, with Pitch Anchor forced to 0 (the field alone) and to 1 (the sine alone). Levels are the\nA-weighted level of the loudest second of the render, in dBFS (*silent*: exact silence). *Field part* is the\nAnchor-0 level scaled by (1 − Anchor), i.e. the level of the field-derived signal inside the preset as set; *sine\npart* likewise from the Anchor-1 level; both are derived from the two measurements, not measured separately. MOR-11\nasks that at least half of the presets have Anchor ≤ 0.1 with audible field-derived output: the column to read is\n*Anchor 0*.\n"
    );
    let _ = writeln!(
        m,
        "| Preset | Engine | Anchor | Key | As set | Anchor 0 | Anchor 1 | Field part | Sine part | Field − sine |\n|---|---|---:|---:|---:|---:|---:|---:|---:|---:|"
    );
    let mut low_anchor_audible = 0;
    for p in FACTORY.iter() {
        let anchor = p.values().get(P::Anchor);
        let mut audible = true;
        for key in KEYS {
            let level = |tag: &str| find(p.name, &format!("key{key}{tag}")).map_or(-300.0, |e| e.measured.loudest_dba);
            let (set, zero, one) = (level(""), level("-anchor0"), level("-anchor1"));
            let field = if anchor < 1.0 && zero > -200.0 { zero + db(1.0 - anchor) } else { -300.0 };
            let sine = if anchor > 0.0 && one > -200.0 { one + db(anchor) } else { -300.0 };
            audible &= zero > -60.0;
            let _ = writeln!(
                m,
                "| {} | {} | {anchor} | {key} | {} | {} | {} | {} | {} | {} |",
                p.name,
                p.mode().name(),
                dbfs(set),
                dbfs(zero),
                dbfs(one),
                dbfs(field),
                dbfs(sine),
                if field > -200.0 && sine > -200.0 { format!("{:+.1} dB", field - sine) } else { "n/a".to_owned() },
            );
        }
        low_anchor_audible += usize::from(anchor <= 0.1 && audible);
    }
    let _ = writeln!(
        m,
        "\nPresets with Pitch Anchor ≤ 0.1 whose Anchor-0 level is above −60 dB(A) on all four keys: **{low_anchor_audible} of {}**\n(a measured level, not a statement that the field is *heard*).",
        FACTORY.len()
    );

    // Files.
    let _ = writeln!(m, "\n## Files\n");
    let _ = writeln!(
        m,
        "*Variant*: what differs from the preset in this render (the timelines are listed below). *Model time*, *std v*, *std q*\nand *mass* describe the field at the end of the file: model time since the field was last written from its seed,\nstandard deviation of v, contrast (standard deviation of the readout quantity q at the patch's Field Blend), and\nΣ(u + v) per cell. *Peak* and *RMS* are of the whole file. *Held dB(A)* is the A-weighted level, *> 40 Hz* the share of\nthe power above 40 Hz, of the part where keys are held (after its first quarter); *loudest 1 s* is the A-weighted\nlevel of the loudest second. *Prot.* counts output frames above the ceiling's knee (0.85). *Faults* are the solver,\nreadout, voice and output fault counters. The picture `<file>.png` shows the field (v on top, q below) at the start,\nin the middle of the nominal length and at the end; fixed scales, v 0 … 0.5 and q −1 … 1.\n"
    );
    let _ = writeln!(
        m,
        "| File | Preset | Engine | Timeline | Variant | Length | Model time | std v | std q | Mass/cell | Injections | Peak dBFS | RMS dBFS | Held dB(A) | > 40 Hz | Loudest 1 s dB(A) | Prot. | Steals | Faults s/r/v/o | SHA-256 |\n|---|---|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|---|"
    );
    for e in written.iter() {
        let end = e.rendered.snapshots.last().expect("the final snapshot");
        let mt = &e.rendered.meter;
        let _ = writeln!(
            m,
            "| `{}` | {} | {} | {} | {} | {:.2} s | {:.0} | {:.4} | {:.4} | {:.6} | {} | {} | {} | {} | {:.0} % | {} | {} | {} | {}/{}/{}/{} | `{}` |",
            e.file,
            e.job.preset,
            e.job.engine.name(),
            e.job.scenario.name,
            if e.job.variant.is_empty() { "as set" } else { &e.job.variant },
            e.measured.seconds,
            end.model_time,
            end.std_v,
            end.std_q,
            end.mass_per_cell,
            mt.injections,
            dbfs(e.measured.peak_db),
            dbfs(e.measured.rms_db),
            dbfs(e.measured.held.a_weighted_db),
            100.0 * e.measured.held.audible_share,
            dbfs(e.measured.loudest_dba),
            mt.protection,
            mt.steals,
            mt.solver_faults,
            mt.readout_faults,
            mt.voice_faults,
            mt.output_faults,
            e.hash
        );
    }

    // Comparisons.
    let _ = writeln!(m, "\n## What the field does to the sound: the same timeline, one thing changed\n");
    let _ = writeln!(
        m,
        "For each pair: the level of the sample-by-sample difference of the two files relative to the first one, in dB\n(0 dB: the difference is as loud as the file; *identical*: not one sample differs), the time of the first sample that\ndiffers, and std v at the end of each. A pair that is identical shows that the changed control had no effect on that\nrender (for example Injection on a preset whose Injection is already 0, or a frozen field on a preset that is frozen).\n"
    );
    let _ = writeln!(
        m,
        "| Preset | Engine | Pair | Difference | First difference at | std v at the end (first / second) |\n|---|---|---|---:|---:|---|"
    );
    let pairs = [
        ("repeat", "repeat-injection-0", "repeated key: Injection as set / Injection 0"),
        ("regions", "regions-injection-0", "two regions, then a sustained note: Injection as set / Injection 0"),
        ("sustain", "sustain-frozen", "sustained note: evolving / frozen from the start"),
        ("sustain", "sustain-reseed", "sustained note: as set / new Seed in mid-note"),
        ("sustain", "sustain-stateload", "sustained note: as set / state load in mid-note"),
    ];
    for p in FACTORY.iter() {
        for (a, b, label) in pairs {
            let (Some(x), Some(y)) = (find(p.name, a), find(p.name, b)) else { continue };
            let (level, first) = difference(&x.rendered.audio, &y.rendered.audio);
            let _ = writeln!(
                m,
                "| {} | {} | {label} | {} | {} | {:.4} / {:.4} |",
                p.name,
                p.mode().name(),
                if first.is_none() { "identical".to_owned() } else { format!("{level:.1} dB") },
                first.map_or("never".to_owned(), |f| format!("{:.3} s", f as f64 / RATE)),
                x.rendered.snapshots.last().map_or(0.0, |s| s.std_v),
                y.rendered.snapshots.last().map_or(0.0, |s| s.std_v),
            );
        }
    }
    let mut replay_ok = true;
    if let Some((name, seed)) = replay {
        let (a, b, c) = (find(name, "repeat"), find(name, "repeat-again"), find(name, &format!("repeat-seed-{seed}")));
        if let (Some(a), Some(b), Some(c)) = (a, b, c) {
            replay_ok = a.hash == b.hash;
            let _ = writeln!(
                m,
                "\n**Seeded replay.** `{}` and `{}` are the same patch and events rendered twice: {}. `{}` is the same with Seed {seed}:\n{}.",
                a.file,
                b.file,
                if replay_ok { "identical SHA-256 (verified)" } else { "DIFFERENT FILES (FAILED)" },
                c.file,
                if a.hash != c.hash { "a different file (verified)" } else { "the SAME file: the seed had no effect on this render" }
            );
        }
    }

    // Distances.
    let chords: Vec<&Entry> = entries.iter().filter(|e| e.job.tag == "chord" && e.job.preset != default_name).collect();
    let mut closest = (f64::MAX, String::new(), String::new());
    let _ = writeln!(m, "\n## How different the presets are\n");
    let _ = writeln!(
        m,
        "Distance between two presets playing the same chord: the RMS difference, in dB, of their ten octave-band levels,\neight time-slice levels, stereo width and the share of power away from the strongest line. 0 would be identical files.\n"
    );
    if chords.len() < 2 {
        let _ = writeln!(
            m,
            "Not applicable: there {} {} factory preset{}.",
            if chords.len() == 1 { "is" } else { "are" },
            chords.len(),
            if chords.len() == 1 { "" } else { "s" }
        );
    } else {
        let _ = writeln!(m, "| Preset | Engine | Nearest other preset | Distance (dB) |\n|---|---|---|---:|");
        for a in chords.iter() {
            let mut nearest = (f64::MAX, "");
            for b in chords.iter() {
                if a.job.preset != b.job.preset {
                    let d = distance(&a.measured, &b.measured);
                    if d < nearest.0 {
                        nearest = (d, &b.job.preset);
                    }
                    if d < closest.0 {
                        closest = (d, a.job.preset.clone(), b.job.preset.clone());
                    }
                }
            }
            let _ = writeln!(m, "| {} | {} | {} | {:.1} |", a.job.preset, a.job.engine.name(), nearest.1, nearest.0);
        }
        let _ = writeln!(
            m,
            "\nClosest pair overall: **{}** and **{}**, {:.1} dB apart (minimum accepted: {MIN_PRESET_DISTANCE_DB} dB).",
            closest.1, closest.2, closest.0
        );
    }

    // Timelines.
    let _ = writeln!(m, "\n## Timelines (exact input events)\n");
    let _ = writeln!(
        m,
        "Frames at {RATE} Hz; events of one frame are applied in the order listed. `midi` notes carry no note ID. A variant's own\nevents (a new Seed, a state load) are in the *Variant* column of the file table and in `manifest.json`.\n"
    );
    let mut seen: Vec<String> = Vec::new();
    for e in written.iter() {
        let key = format!("{} ({:.0} s)", e.job.scenario.name, e.job.scenario.frames as f64 / RATE);
        if !e.job.variant.is_empty() && e.job.variant != "injection=0" && !e.job.variant.starts_with("freeze") || seen.contains(&key) {
            continue;
        }
        seen.push(key.clone());
        let events = scenario::event_list(&e.job.scenario);
        let _ = writeln!(
            m,
            "* **{key}**: {}. Nominal length {} frames, keys and pedal up at frame {}. {} events:\n  `{}`",
            e.job.scenario.description,
            e.job.scenario.frames,
            e.job.scenario.released_at,
            events.len(),
            events.join("; ")
        );
    }

    // Violations.
    let violations: Vec<String> =
        entries.iter().flat_map(|e| e.violations.iter().map(move |v| format!("{} / {}: {v}", e.job.preset, e.job.tag))).collect();
    let _ = writeln!(m, "\n## Violations\n");
    if violations.is_empty() && replay_ok {
        let _ = writeln!(
            m,
            "None: every render ended in silence within the longest release, stayed at or below the ceiling ({}) and reported\nno solver, readout, voice or output fault, no rejected call and no malformed event.",
            mor_core::engine::CEILING
        );
    } else {
        for v in &violations {
            let _ = writeln!(m, "* {v}");
        }
        if !replay_ok {
            let _ = writeln!(m, "* the same seed and events gave two different files");
        }
    }
    let silent: Vec<&str> = written.iter().filter(|e| e.measured.peak == 0.0).map(|e| e.file.as_str()).collect();
    if !silent.is_empty() {
        let _ = writeln!(
            m,
            "\nExactly silent files (not a fault: Pitch Anchor 0 on a flat field is silent by design, but a preset should not\nbe): {}.",
            silent.iter().map(|f| format!("`{f}`")).collect::<Vec<_>>().join(", ")
        );
    }

    let _ = writeln!(m, "\n## What a person has to judge (gate MOR-15, not done by this tool)\n");
    for line in [
        "Does Scan evolve and play musically, and does its timbre follow the field (compare `…--sustain.wav` with `…--sustain-frozen.wav`)?",
        "Is Spectrum audibly different from Scan on the same field, and Colony from both?",
        "Does Colony respond to activity (the strikes of `…--repeat.wav`, the drones) or only to the note-on?",
        "Do notes alter later notes (compare `…--repeat.wav` with `…--repeat-injection-0.wav`, and the `regions` pairs)?",
        "Are the reseed and the state load in mid-note free of clicks (`…--sustain-reseed.wav`, `…--sustain-stateload.wav`)?",
        "Are the bend and pedal files smooth? Are levels predictable from preset to preset and from low to high keys?",
        "Is any preset unexpectedly dead, harsh or too loud? Are mild and strong settings both useful?",
        "Routed into Mutation or Event Horizon in a host, does the chain make musical sense?",
    ] {
        let _ = writeln!(m, "- [ ] {line}");
    }
    std::fs::write(out.join("manifest.md"), &m)?;

    let json: Vec<serde_json::Value> = written
        .iter()
        .map(|e| {
            let mt = &e.rendered.meter;
            serde_json::json!({
                "file": e.file,
                "picture": e.picture,
                "preset": e.job.preset,
                "engine": e.job.engine.name(),
                "timeline": e.job.scenario.name,
                "timeline_description": e.job.scenario.description,
                "variant": e.job.variant,
                "morphogenesis_version": mor_core::VERSION,
                "revision": revision,
                "target": env!("XTASK_TARGET"),
                "sample_rate": RATE,
                "seed": e.job.values.seed(),
                "params": DESCRIPTORS.iter().map(|d| (d.key.to_owned(), serde_json::json!(e.job.values.get(d.id)))).collect::<serde_json::Map<_, _>>(),
                "params_not_default": patch_diff(&e.job.values),
                "nominal_frames": e.job.scenario.frames,
                "released_at_frame": e.job.scenario.released_at,
                "events": scenario::event_list(&e.job.scenario),
                "field": e.rendered.snapshots.iter().map(|s| serde_json::json!({
                    "frame": s.frame,
                    "model_time": s.model_time,
                    "mean_v": s.mean_v,
                    "std_v": s.std_v,
                    "std_q": s.std_q,
                    "mass_per_cell": s.mass_per_cell,
                    "tile_activity_mean": s.tile_mean,
                })).collect::<Vec<_>>(),
                "seconds": e.measured.seconds,
                "peak": e.measured.peak,
                "peak_dbfs": e.measured.peak_db,
                "pre_ceiling_peak": e.rendered.pre_peak,
                "rms_dbfs": e.measured.rms_db,
                "held_rms_dbfs": e.measured.held.rms_db,
                "held_a_weighted_dbfs": e.measured.held.a_weighted_db,
                "held_share_above_40_hz": e.measured.held.audible_share,
                "loudest_second_a_weighted_dbfs": e.measured.loudest_dba,
                "injections": mt.injections,
                "protection_frames": mt.protection,
                "steals": mt.steals,
                "solver_faults": mt.solver_faults,
                "readout_faults": mt.readout_faults,
                "voice_faults": mt.voice_faults,
                "output_faults": mt.output_faults,
                "rejected_calls": mt.rejected_calls,
                "malformed_events": mt.malformed_events,
                "ended_in_silence": e.rendered.ended,
                "violations": e.violations,
                "sha256": e.hash,
            })
        })
        .collect();
    std::fs::write(out.join("manifest.json"), serde_json::to_string_pretty(&json)?)?;
    if let Some(path) = args.get("--manifest") {
        if let Some(dir) = Path::new(path).parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir)?;
            }
        }
        std::fs::write(path, &m)?;
        println!("wrote {path}");
    }
    println!(
        "rendered {} files ({} pictures) for {} factory presets to {} in {:.0} s",
        written.len(),
        written.len(),
        FACTORY.len(),
        out.display(),
        started.elapsed().as_secs_f64()
    );
    if !violations.is_empty() || !replay_ok {
        return Err(format!("{} violation(s); see the manifest", violations.len() + usize::from(!replay_ok)).into());
    }
    // Two presets that measure the same are one preset too many.
    if chords.len() >= 2 && closest.0 < MIN_PRESET_DISTANCE_DB {
        return Err(format!(
            "presets {} and {} are only {:.2} dB apart (minimum {MIN_PRESET_DISTANCE_DB})",
            closest.1, closest.2, closest.0
        )
        .into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_and_job_lists_are_what_the_manifest_documents() {
        assert_eq!(slug("Bioluminescence"), "bioluminescence");
        assert_eq!(slug("Spore  Bells (II)"), "spore-bells-ii");
        let values = ParamValues::default();
        let plain = jobs_for("X", &values, false).unwrap();
        let tags: Vec<&str> = plain.iter().filter(|j| j.write).map(|j| j.tag.as_str()).collect();
        assert_eq!(
            tags,
            [
                "key36",
                "key57",
                "key69",
                "key84",
                "chord",
                "sustain",
                "sustain-frozen",
                "sustain-reseed",
                "sustain-stateload",
                "repeat",
                "repeat-injection-0",
                "drone"
            ]
        );
        assert_eq!(plain.iter().filter(|j| !j.write).count(), 8, "Anchor 0 and 1 on four keys");
        let with_extras = jobs_for("X", &values, true).unwrap();
        assert_eq!(with_extras.iter().filter(|j| j.write).count(), tags.len() + 4);
        // A frozen patch has no drone.
        assert!(!jobs_for("X", &values.with(P::Freeze, 1.0), false).unwrap().iter().any(|j| j.tag == "drone"));
        let drone = plain.iter().find(|j| j.tag == "drone").unwrap();
        assert!(drone.scenario.frames as f64 / RATE >= 30.0);
        let reseed = plain.iter().find(|j| j.tag == "sustain-reseed").unwrap();
        assert!(scenario::event_list(&reseed.scenario).iter().any(|e| e.contains("seed=2027")));
        let load = plain.iter().find(|j| j.tag == "sustain-stateload").unwrap();
        assert_eq!(load.scenario.loads.len(), 1);
    }

    #[test]
    fn differences_and_distances_are_zero_only_for_the_same_file() {
        let s = scenario::build("note", RATE, 2.0).unwrap();
        let a = scenario::render(&ParamValues::default(), RATE, &s, 96_000, &[]).unwrap();
        let b = scenario::render(&ParamValues::default().with(P::Anchor, 1.0), RATE, &s, 96_000, &[]).unwrap();
        assert_eq!(difference(&a.audio, &a.audio), (-300.0, None));
        let (level, first) = difference(&a.audio, &b.audio);
        assert!(level > -40.0 && first.is_some(), "{level} {first:?}");
        let (ma, mb) = (measure(&a.audio, s.released_at as usize), measure(&b.audio, s.released_at as usize));
        assert_eq!(distance(&ma, &ma), 0.0);
        assert!(distance(&ma, &mb) > 0.0);
        assert!(ma.loudest_dba > -80.0 && ma.loudest_dba < 0.0 && ma.peak > 0.0);
        assert_eq!(dbfs(-300.0), "silent");
    }

    /// MOR-11 (as far as a tool can check it): every factory patch renders,
    /// ends in silence, stays inside the rules, and its default-keyed note is not silent.
    #[test]
    fn every_factory_preset_renders_finite_and_bounded() {
        let chord = scenario::build("chord", RATE, 3.0).unwrap();
        for p in FACTORY.iter() {
            let r = scenario::render(&p.values(), RATE, &chord, release_tail_frames(RATE), &[]).unwrap();
            assert!(r.ended, "{}: the release did not end", p.name);
            assert!(r.audio.is_finite() && r.audio.peak() <= mor_core::engine::CEILING, "{}", p.name);
            assert_eq!(scenario::fault_count(&r.meter), 0, "{}", p.name);
            assert_eq!((*r.audio.l.last().unwrap(), *r.audio.r.last().unwrap()), (0.0, 0.0), "{}", p.name);
            assert!(r.audio.peak() > 0.001, "{}: nearly silent (peak {})", p.name, r.audio.peak());
        }
    }
}
