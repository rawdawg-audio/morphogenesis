//! Measures the World engine by itself: level and peak of each world over a
//! short phrase (what its output scale is set from) and its cost per sample.
//!
//! `cargo run --release -p morphogenesis-core --example world`

use mor_core::engine::key_hz;
use mor_core::world::{World, NAMES, WORLDS};
use std::time::Instant;

fn main() {
    let rate = 48_000.0;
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
