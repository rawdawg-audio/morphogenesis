//! Morphogenesis developer tools.
//!
//! ```text
//! cargo xtask render   --preset "Bioluminescence" --input chord --seconds 15 --out bloom.wav
//!                      [--rate 48000] [--seed N] [--release-seconds N] [--set key=value ...]
//! cargo xtask survey   --out artifacts/survey [--quick]
//! cargo xtask listen   --out artifacts/listening [--manifest docs/verification/listening-manifest.md]
//! cargo xtask render   --preset "Struck Rooms" --input hits --seconds 60 --release-seconds 22 --out rooms.wav
//!                      (a World preset, ADR 0009, on a phrase of the fifth offline round: hits, sparse or long)
//! cargo xtask bench    [--seconds 10] [--package dist/<package>] [--target-minutes 10 [--enforce-target]]
//!                      [--out docs/verification/bench.md]
//! cargo xtask bench    --world-only [--seconds 10] [--out docs/verification/bench-world.md]
//! cargo xtask soak     --minutes 30 [--package dist/<package>] [--log docs/verification/logs/soak.txt]
//! cargo xtask package  [--target x86_64-pc-windows-gnu] [--out dist] [--notices FILE]
//! cargo xtask install  --from dist/<package> [--clap-dir DIR] [--vst3-dir DIR] [--force]
//! cargo xtask abi-smoke --package dist/<package> [--expect-version X.Y.Z]
//!                      (or --clap <file> and/or --vst3 <bundle-or-file>; exit codes in xtask/src/abi.rs)
//! ```
//!
//! Everything here runs the production solver and engine or loads the real
//! plugin binaries; nothing is simulated and nothing opens an audio device.
//!
//! The tools are adapted from Attractor's `xtask` (same owner, AGPL; ADR 0001
//! records the provenance): the command line, the package layout, the
//! checksum verification, the ABI smoke test and the exit codes are its; the
//! survey, the field pictures and everything specific to the chemical field
//! are new.

mod abi;
mod bench;
mod dynamics;
mod excitable;
mod host;
mod listen;
mod models;
mod package;
mod png;
mod scenario;
mod soak;
mod survey;

use mor_core::analysis::Stereo;
use mor_core::params::{ParamId, ParamValues, DESCRIPTORS};
use mor_core::presets;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

pub type Res<T> = Result<T, Box<dyn std::error::Error>>;

/// Minimal `--key value` argument reader.
pub struct Args(Vec<String>);

impl Args {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.iter().position(|a| a == key).and_then(|i| self.0.get(i + 1)).map(|s| s.as_str())
    }
    pub fn all(&self, key: &str) -> Vec<&str> {
        self.0.iter().enumerate().filter(|(_, a)| *a == key).filter_map(|(i, _)| self.0.get(i + 1)).map(|s| s.as_str()).collect()
    }
    pub fn flag(&self, key: &str) -> bool {
        self.0.iter().any(|a| a == key)
    }
    pub fn num<T: std::str::FromStr>(&self, key: &str, default: T) -> Res<T> {
        match self.get(key) {
            Some(v) => v.parse().map_err(|_| format!("{key}: `{v}` is not a valid number").into()),
            None => Ok(default),
        }
    }
}

/// Repository root (the directory that holds the workspace manifest).
pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask lives in the workspace").to_path_buf()
}

/// Lower-case hexadecimal SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Lower-case hexadecimal SHA-256 of a file.
pub fn sha256_file(path: &Path) -> Res<String> {
    Ok(sha256_hex(&std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?))
}

/// The commit the tool was run from, with `+dirty` if the work tree had
/// changes (tracked or untracked), or `unknown` outside a git checkout.
pub fn git_revision() -> String {
    let run = |args: &[&str]| std::process::Command::new("git").args(args).current_dir(root()).output().ok().filter(|o| o.status.success());
    let Some(head) = run(&["rev-parse", "HEAD"]) else { return "unknown".into() };
    let dirty = run(&["status", "--porcelain"]).is_some_and(|o| !o.stdout.is_empty());
    format!("{}{}", String::from_utf8_lossy(&head.stdout).trim(), if dirty { "+dirty" } else { "" })
}

/// Runs `work` on every item, on as many threads as the machine offers, and
/// returns the results in the order of the items. Offline tools only.
pub fn parallel<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).min(items.len().max(1));
    let next = AtomicUsize::new(0);
    let mut slots: Vec<Option<R>> = (0..items.len()).map(|_| None).collect();
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= items.len() {
                            break done;
                        }
                        done.push((i, work(&items[i])));
                    }
                })
            })
            .collect();
        for handle in handles {
            for (i, result) in handle.join().expect("a worker thread panicked") {
                slots[i] = Some(result);
            }
        }
    });
    slots.into_iter().map(|s| s.expect("every item was processed")).collect()
}

/// Most frames one WAV file may hold: 2²⁶ (512 MiB of 32-bit stereo; 23
/// minutes at 48 kHz). A render that would exceed it is refused.
pub const MAX_WAV_FRAMES: u64 = 1 << 26;

/// Writes a 32-bit float stereo WAV exactly as rendered (no normalization,
/// no dither, no gain).
pub fn write_wav(path: &Path, audio: &Stereo, sample_rate: u32) -> Res<()> {
    if audio.len() as u64 > MAX_WAV_FRAMES {
        return Err(format!("{}: {} frames is more than one file may hold ({MAX_WAV_FRAMES})", path.display(), audio.len()).into());
    }
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir)?;
        }
    }
    let spec = hound::WavSpec { channels: 2, sample_rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut w = hound::WavWriter::create(path, spec)?;
    for (l, r) in audio.l.iter().zip(audio.r.iter()) {
        w.write_sample(*l)?;
        w.write_sample(*r)?;
    }
    w.finalize()?;
    Ok(())
}

/// The patch a command line asks for: a factory preset (default: the
/// default patch) with `--set key=value` overrides in plain units and an
/// optional `--seed`.
pub fn values_from(args: &Args) -> Res<ParamValues> {
    let v = match args.get("--preset") {
        Some(name) => {
            let known = || presets::FACTORY.iter().chain(presets::WORLD.iter()).map(|p| p.name).collect::<Vec<_>>().join(", ");
            presets::find(name).ok_or_else(|| format!("unknown preset `{name}` (factory and world presets: {})", known()))?.values()
        }
        None => ParamValues::default(),
    };
    with_overrides(v, args)
}

/// Applies `--set key=value` (`--param` is accepted as the same thing, as in
/// Attractor's tools) and `--seed` to a patch, in that order.
pub fn with_overrides(mut v: ParamValues, args: &Args) -> Res<ParamValues> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    for flag in ["--set", "--param"] {
        for kv in args.all(flag) {
            let (k, val) = kv.split_once('=').ok_or_else(|| format!("{flag} expects key=value (plain units)"))?;
            pairs.push((k.to_owned(), val.to_owned()));
        }
    }
    if let Some(seed) = args.get("--seed") {
        pairs.push(("seed".to_owned(), seed.to_owned()));
    }
    for (k, val) in pairs {
        let keys = || DESCRIPTORS.iter().map(|d| d.key).collect::<Vec<_>>().join(", ");
        let id = ParamId::from_key(&k).ok_or_else(|| format!("unknown parameter key `{k}` (keys: {})", keys()))?;
        let plain: f64 = val.parse().map_err(|_| format!("{k}: `{val}` is not a number"))?;
        if !id.desc().is_valid_plain(plain) {
            return Err(format!("{k}={val} is not a valid value ({} … {})", id.desc().min, id.desc().max).into());
        }
        v.set(id, plain);
    }
    Ok(v)
}

/// The parameters of `v` that differ from the schema defaults, as `key=value`.
pub fn patch_diff(v: &ParamValues) -> String {
    let d: Vec<String> = DESCRIPTORS.iter().filter(|d| v.get(d.id) != d.default).map(|d| format!("{}={}", d.key, v.get(d.id))).collect();
    if d.is_empty() {
        "(all defaults)".to_owned()
    } else {
        d.join(" ")
    }
}

fn render(args: &Args) -> Res<()> {
    let rate: f64 = args.num("--rate", 48_000.0)?;
    let seconds: f64 = args.num("--seconds", 10.0)?;
    let release: f64 = args.num("--release-seconds", scenario::DEFAULT_RELEASE_SECONDS)?;
    if !(release.is_finite() && (0.0..=scenario::MAX_RELEASE_SECONDS).contains(&release)) {
        return Err(format!("--release-seconds must be between 0 and {}", scenario::MAX_RELEASE_SECONDS).into());
    }
    let values = values_from(args)?;
    let name = args.get("--input").unwrap_or("chord");
    let scenario = scenario::build(name, rate, seconds)?;
    let tail = (release * rate).round() as u64;
    if scenario.frames + tail > MAX_WAV_FRAMES {
        return Err(format!(
            "{seconds} s (+ {release} s of release) at {rate} Hz is {} frames; one file holds at most {MAX_WAV_FRAMES}",
            scenario.frames + tail
        )
        .into());
    }
    let rendered = scenario::render(&values, rate, &scenario, tail, &[])?;
    let out = PathBuf::from(args.get("--out").unwrap_or("render.wav"));
    write_wav(&out, &rendered.audio, rate as u32)?;
    let m = &rendered.meter;
    let end = rendered.snapshots.last().expect("the final snapshot is always taken");
    println!(
        "wrote {} ({:.2} s at {} Hz, {}, fixture `{name}`: {}; keys up at {:.2} s; patch: {})",
        out.display(),
        rendered.audio.len() as f64 / rate,
        rate,
        // What is heard: a world, if one is selected (ADR 0009), else the engine.
        match values.world() {
            0 => format!("{} engine", values.mode().name()),
            w => format!("World engine ({})", mor_core::world::NAMES[w]),
        },
        scenario.description,
        scenario.released_at as f64 / rate,
        patch_diff(&values),
    );
    println!(
        "  peak {:.4}, rms {:.4}, ends in silence: {}; field: model time {:.1}, std(v) {:.4}, std(q) {:.4}, mass/cell {:.6}, {} injections",
        rendered.audio.peak(),
        rendered.audio.rms(),
        rendered.ended,
        end.model_time,
        end.std_v,
        end.std_q,
        end.mass_per_cell,
        m.injections,
    );
    println!(
        "  protection frames {}, steals {}, faults: solver {}, readout {}, voice {}, output {}; sha256 {}",
        m.protection,
        m.steals,
        m.solver_faults,
        m.readout_faults,
        m.voice_faults,
        m.output_faults,
        sha256_file(&out)?
    );
    if scenario::fault_count(m) != 0 {
        return Err("the engine reported a fault during an offline render".into());
    }
    Ok(())
}

fn usage() {
    eprintln!("usage: cargo xtask <render|survey|models|dynamics|excitable|listen|bench|soak|package|install|abi-smoke> [options]\nsee xtask/src/main.rs for the options of each command");
}

fn main() {
    let mut argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.is_empty() {
        usage();
        std::process::exit(2);
    }
    let cmd = argv.remove(0);
    let args = Args(argv);
    let result = match cmd.as_str() {
        "render" => render(&args),
        "survey" => survey::run(&args),
        "models" => models::run(&args),
        "dynamics" => dynamics::run(&args),
        "excitable" => excitable::run(&args),
        "listen" => listen::run(&args),
        "bench" => bench::bench(&args),
        "soak" => soak::soak(&args),
        "package" => package::package(&args),
        "install" => package::install(&args),
        "abi-smoke" => abi::run(&args),
        _ => {
            usage();
            std::process::exit(2);
        }
    };
    if let Err(e) = result {
        eprintln!("xtask {cmd}: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Args {
        Args(list.iter().map(|s| s.to_string()).collect())
    }

    #[test]
    fn overrides_are_validated_and_applied_in_order() {
        let v = with_overrides(ParamValues::default(), &args(&["--set", "feed=0.03", "--param", "kill=0.057", "--seed", "7"])).unwrap();
        assert_eq!((v.get(ParamId::Feed), v.get(ParamId::Kill), v.seed()), (0.03, 0.057, 7));
        assert_eq!(patch_diff(&v), "feed=0.03 kill=0.057 seed=7");
        assert_eq!(patch_diff(&ParamValues::default()), "(all defaults)");
        for bad in [["--set", "feed=9"], ["--set", "nonsense=1"], ["--set", "feed"], ["--set", "feed=abc"], ["--seed", "70000"]] {
            assert!(with_overrides(ParamValues::default(), &args(&bad)).is_err(), "{bad:?}");
        }
        assert!(values_from(&args(&["--preset", "No Such Preset"])).is_err());
        for p in presets::FACTORY.iter().chain(presets::WORLD.iter()) {
            assert_eq!(values_from(&args(&["--preset", p.name])).unwrap(), p.values());
        }
    }

    #[test]
    fn parallel_keeps_the_order_of_its_items() {
        let items: Vec<u64> = (0..100).collect();
        assert_eq!(parallel(&items, |i| i * i), items.iter().map(|i| i * i).collect::<Vec<_>>());
        assert!(parallel(&Vec::<u64>::new(), |i| *i).is_empty());
    }
}
