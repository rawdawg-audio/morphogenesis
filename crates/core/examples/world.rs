//! Measures the World engine by itself: level and peak of each world over a
//! short phrase (what its output scale is set from) and its cost per sample.
//!
//! `cargo run --release -p morphogenesis-core --example world`

use mor_core::engine::key_hz;
use mor_core::world::{World, NAMES, WORLDS};
use std::time::Instant;

fn main() {
    let rate = 48_000.0;
    by_key(rate);
    // A yardstick taken in the same run: one substep of the production Gray–Scott solver (about 14 µs on this
    // machine when nothing else runs). The machine is shared, so costs are also given as multiples of it.
    let mut field = mor_core::field::Field::new(2026);
    let chemistry = mor_core::field::Chemistry::new(0.018, 0.047, 0.16, 0.5);
    let started = Instant::now();
    for _ in 0..20_000 {
        field.step(&chemistry).unwrap();
    }
    let yard = started.elapsed().as_secs_f64() / 20_000.0;
    println!("one Gray–Scott substep now: {:.2} µs", yard * 1e6);
    println!("{:<18} {:>9} {:>9} {:>12} {:>10}", "world", "rms dBFS", "peak", "µs / sample", "of a core");
    for kind in 1..=WORLDS {
        let mut w = World::new(rate);
        w.select(kind, 2026);
        let frames = 12 * 48_000;
        let (mut sum, mut peak) = (0.0f64, 0.0f64);
        let started = Instant::now();
        for n in 0..frames {
            for (at, key) in [(24_000, 45u8), (192_000, 52), (384_000, 57)] {
                if n == at {
                    w.strike(key, 0.8, key_hz(key as f64), true);
                }
            }
            let (l, r) = w.tick(n < 528_000, n < 528_000, false, 1.0);
            sum += l * l + r * r;
            peak = peak.max(l.abs()).max(r.abs());
        }
        let per = started.elapsed().as_secs_f64() / frames as f64;
        println!(
            "{:<18} {:>9.1} {:>9.4} {:>12.2} {:>9.0} %  {:.2} substeps",
            NAMES[kind],
            10.0 * (sum / (2 * frames) as f64).max(1e-30).log10(),
            peak,
            per * 1e6,
            100.0 * per * rate,
            per / yard
        );
    }
}

/// One Gray–Scott substep, timed now: the yardstick the costs are given in on a shared machine.
fn substep() -> f64 {
    let mut field = mor_core::field::Field::new(2026);
    let chemistry = mor_core::field::Chemistry::new(0.018, 0.047, 0.16, 0.5);
    let started = Instant::now();
    for _ in 0..5_000 {
        field.step(&chemistry).unwrap();
    }
    started.elapsed().as_secs_f64() / 5_000.0
}

/// The worlds whose medium is clocked by the key cost more the higher the key (ADR 0009): four seconds of one
/// held note on A2, A3, A4, C5 and C6, each against a substep timed just before it.
fn by_key(rate: f64) {
    println!("{:<14} {:>5} {:>18} {:>12} {:>10}", "world", "key", "steps of the medium", "µs / sample", "substeps");
    for kind in [1usize, 4, 9] {
        for (key, name) in [(45u8, "A2"), (57, "A3"), (69, "A4"), (72, "C5"), (84, "C6")] {
            let yard = substep();
            let mut w = World::new(rate);
            w.select(kind, 2026);
            w.strike(key, 1.0, key_hz(key as f64), true);
            let frames = 4 * 48_000;
            let started = Instant::now();
            for _ in 0..frames {
                std::hint::black_box(w.tick(true, true, false, 1.0));
            }
            let per = started.elapsed().as_secs_f64() / frames as f64;
            let steps = (key_hz(key as f64) / 110.0 * 48_000.0 / rate).min(5.0);
            println!("{:<14} {:>5} {:>18.2} {:>12.2} {:>10.2}", NAMES[kind], name, steps, per * 1e6, per / yard);
        }
    }
    println!();
}
