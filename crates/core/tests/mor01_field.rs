//! MOR-01: the shared reaction-diffusion field (TDD §3).
//!
//! Hand fixtures of each stage, periodic boundaries and orientation,
//! constant equilibria, positivity and mass over the admitted domain, the
//! production step against an independently written one on the actual
//! grid, step-halving convergence against an unsplit RK4 reference, the
//! seeded initial field against a brute-force reference, the regimes of the
//! design's own preliminary experiment (extinction included), and the fault
//! path with retention of the last good field.

mod common;

use common::{Chem, Grid};
use mor_core::field::seed::{patches, splitmix64, unit};
use mor_core::field::solver::{check, substep, substep_n, Coefficients, Violation, MASS_MAX, U_MAX, V_FLOOR};
use mor_core::field::{Chemistry, Field, CELLS, DT, N};

fn chem(f: f64, k: f64, du: f64, ratio: f64) -> (Chemistry, Chem) {
    (Chemistry::new(f, k, du, ratio), Chem { f, k, du, dv: du * ratio })
}

/// The production substep on an `n × n` grid with step `dt`.
fn production(g: &Grid, c: &Chemistry, dt: f64) -> Grid {
    let mut out = g.clone();
    substep_n(g.n, &Coefficients::with_dt(c, dt), &g.u, &g.v, &mut out.u, &mut out.v);
    out
}

fn max_abs(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b.iter()).map(|(x, y)| (x - y).abs()).fold(0.0, f64::max)
}

fn field_grid(f: &Field) -> Grid {
    Grid { n: N, u: f.u().to_vec(), v: f.v().to_vec() }
}

#[test]
fn the_grid_and_step_are_the_contract() {
    assert_eq!((N, CELLS, DT), (64, 4096, 0.5));
    assert_eq!(mor_core::field::MAX_STEPS, 16);
    assert_eq!(mor_core::field::TICK_HZ, 60);
    // Courant numbers at the edge of the domain keep the stencil convex.
    let k = Coefficients::new(&Chemistry::new(0.08, 0.075, 0.24, 0.75));
    assert!((k.au - 0.12).abs() < 1e-15 && (k.av - 0.09).abs() < 1e-15);
    assert!(k.cu > 0.0 && k.cv > 0.0 && k.b <= k.a && k.a < 1.0);
}

/// Stage 1 by hand: a unit spike of `u` (as a deficit) and of `v` on a 4×4
/// torus spreads `α` to each of its four neighbours and keeps `1 − 4α`.
#[test]
fn diffusion_by_hand() {
    // F = k = 0 and v = 0 where u is tested: stages 2 and 3 are the identity.
    let (c, _) = chem(0.0, 0.0, 0.16, 0.5);
    let mut g = Grid::uniform(4, 1.0, 0.0);
    g.u[5] = 0.0; // (x 1, y 1)
    let out = production(&g, &c, 0.5);
    let a = 0.16 * 0.5;
    for (i, got) in out.u.iter().enumerate() {
        let want = match i {
            5 => 4.0 * a,             // 0·(1 − 4α) + α·4
            1 | 9 | 4 | 6 => 1.0 - a, // lost α to the hole
            _ => 1.0,
        };
        assert!((got - want).abs() < 1e-15, "u cell {i}: {got} vs {want}");
    }
    assert!(out.v.iter().all(|v| *v == 0.0));
    // The same for v with its own coefficient (Dv = 0.08), with u = 0 so nothing reacts.
    let mut g = Grid::uniform(4, 0.0, 0.0);
    g.v[5] = 1.0;
    let out = production(&g, &c, 0.5);
    let a = 0.08 * 0.5;
    for (i, got) in out.v.iter().enumerate() {
        let want = match i {
            5 => 1.0 - 4.0 * a,
            1 | 9 | 4 | 6 => a,
            _ => 0.0,
        };
        assert!((got - want).abs() < 1e-15, "v cell {i}: {got} vs {want}");
    }
    assert!(out.u.iter().all(|u| *u == 0.0));
}

/// Stage 2 by hand: with no diffusion and no feed, one cell moves
/// `d = U·q/(1 + q)`, `q = dt·V²`, from u to v.
#[test]
fn reaction_by_hand() {
    let c = Chemistry { feed: 0.0, kill: 0.0, du: 0.0, dv: 0.0 };
    for (u, v) in [(1.0, 0.5), (0.5, 0.25), (0.8, 1.0), (0.3, 2.0), (1.0, 0.0), (0.0, 0.7)] {
        let g = Grid::uniform(2, u, v);
        let out = production(&g, &c, 0.5);
        let q = 0.5 * v * v;
        let d = u * q / (1.0 + q);
        assert!((out.u[0] - (u - d)).abs() < 1e-15 && (out.v[0] - (v + d)).abs() < 1e-15, "({u}, {v})");
        assert!((out.u[0] + out.v[0] - (u + v)).abs() < 1e-15, "the transfer conserves u + v");
        assert!(out.u[0] >= 0.0 && out.u[0] <= u, "0 ≤ d ≤ U");
    }
    // Worked numbers: U = 1, V = ½, dt = ½: q = 1/8, d = 1/9.
    let out = production(&Grid::uniform(2, 1.0, 0.5), &c, 0.5);
    assert!((out.u[3] - 8.0 / 9.0).abs() < 1e-15 && (out.v[3] - (0.5 + 1.0 / 9.0)).abs() < 1e-15);
}

/// Stage 3 by hand: with no diffusion and v = 0 (then u = 0), the exact
/// exponentials of the linear part.
#[test]
fn feed_and_removal_by_hand() {
    let c = Chemistry { feed: 0.035, kill: 0.060, du: 0.0, dv: 0.0 };
    // v = 0: u relaxes towards 1 by a = exp(−F·dt).
    let out = production(&Grid::uniform(2, 0.4, 0.0), &c, 0.5);
    let a = (-0.035f64 * 0.5).exp();
    assert!((out.u[0] - (1.0 - a * 0.6)).abs() < 1e-15, "{}", out.u[0]);
    assert_eq!(out.v[0], 0.0);
    // u = 0: v decays by b = exp(−(F + k)·dt), and u is fed from 0.
    let out = production(&Grid::uniform(2, 0.0, 0.3), &c, 0.5);
    let b = (-(0.035f64 + 0.060) * 0.5).exp();
    assert!((out.v[0] - b * 0.3).abs() < 1e-15, "{}", out.v[0]);
    assert!((out.u[0] - (1.0 - a)).abs() < 1e-15);
    // Reversing feed and kill would be seen: F = 0.01, k = 0.075.
    let c = Chemistry { feed: 0.01, kill: 0.075, du: 0.0, dv: 0.0 };
    let out = production(&Grid::uniform(2, 0.0, 1.0), &c, 0.5);
    assert!((out.u[0] - (1.0 - (-0.005f64).exp())).abs() < 1e-15);
    assert!((out.v[0] - (-0.0425f64).exp()).abs() < 1e-15);
}

/// The wrap on both axes and both edges, and that x is the column and y the row.
#[test]
fn boundaries_are_periodic_and_x_y_are_not_swapped() {
    let c = Chemistry { feed: 0.0, kill: 0.0, du: 0.16, dv: 0.0 };
    let k = Coefficients::new(&c);
    let run = |x: usize, y: usize| {
        let mut u = vec![1.0; CELLS];
        u[y * N + x] = 0.0;
        let v = vec![0.0; CELLS];
        let (mut un, mut vn) = (vec![0.0; CELLS], vec![0.0; CELLS]);
        substep(&k, &u, &v, &mut un, &mut vn);
        un
    };
    let touched = |u: &[f64]| -> Vec<(usize, usize)> {
        let mut t: Vec<(usize, usize)> = (0..CELLS).filter(|i| u[*i] != 1.0).map(|i| (i % N, i / N)).collect();
        t.sort();
        t
    };
    // Interior.
    assert_eq!(touched(&run(3, 5)), vec![(2, 5), (3, 4), (3, 5), (3, 6), (4, 5)]);
    // The four corners and the four edges wrap to the opposite side.
    assert_eq!(touched(&run(0, 0)), vec![(0, 0), (0, 1), (0, 63), (1, 0), (63, 0)]);
    assert_eq!(touched(&run(63, 63)), vec![(0, 63), (62, 63), (63, 0), (63, 62), (63, 63)]);
    assert_eq!(touched(&run(63, 0)), vec![(0, 0), (62, 0), (63, 0), (63, 1), (63, 63)]);
    assert_eq!(touched(&run(0, 63)), vec![(0, 0), (0, 62), (0, 63), (1, 63), (63, 63)]);
    assert_eq!(touched(&run(0, 20)), vec![(0, 19), (0, 20), (0, 21), (1, 20), (63, 20)]);
    assert_eq!(touched(&run(20, 63)), vec![(19, 63), (20, 0), (20, 62), (20, 63), (21, 63)]);
    // Translation by any wrapped offset commutes with the full step, bit for bit.
    let (cf, _) = chem(0.035, 0.060, 0.16, 0.5);
    let k = Coefficients::new(&cf);
    let base = Field::new(2026);
    let (mut un, mut vn) = (vec![0.0; CELLS], vec![0.0; CELLS]);
    substep(&k, base.u(), base.v(), &mut un, &mut vn);
    for (sx, sy) in [(1usize, 0usize), (0, 1), (63, 63), (17, 40), (32, 32)] {
        let shift = |a: &[f64]| -> Vec<f64> { (0..CELLS).map(|i| a[((i / N + N - sy) % N) * N + (i % N + N - sx) % N]).collect() };
        let (su, sv) = (shift(base.u()), shift(base.v()));
        let (mut sun, mut svn) = (vec![0.0; CELLS], vec![0.0; CELLS]);
        substep(&k, &su, &sv, &mut sun, &mut svn);
        assert_eq!(sun, shift(&un), "shift ({sx}, {sy})");
        assert_eq!(svn, shift(&vn), "shift ({sx}, {sy})");
    }
}

/// Uniform fields stay uniform and follow the scalar recursion; the trivial
/// state u = 1, v = 0 is an exact fixed point.
#[test]
fn constant_equilibria() {
    let (c, _) = chem(0.035, 0.060, 0.16, 0.5);
    let mut f = Field::new(2026);
    f.set_cells(&vec![1.0; CELLS], &vec![0.0; CELLS]);
    for _ in 0..200 {
        f.step(&c).unwrap();
    }
    assert!(f.u().iter().all(|u| *u == 1.0) && f.v().iter().all(|v| *v == 0.0), "the trivial state is a fixed point");
    // A uniform reacting state: every cell equal, and equal to the one-cell recursion.
    let (mut u, mut v) = (0.6f64, 0.3f64);
    f.set_cells(&vec![u; CELLS], &vec![v; CELLS]);
    let (a, b) = ((-0.035f64 * DT).exp(), (-0.095f64 * DT).exp());
    for step in 0..400 {
        f.step(&c).unwrap();
        let q = DT * v * v;
        let d = u * q / (1.0 + q);
        (u, v) = (1.0 - a * (1.0 - (u - d)), b * (v + d));
        let (lo, hi) = f.u().iter().fold((f64::MAX, f64::MIN), |m, x| (m.0.min(*x), m.1.max(*x)));
        assert!(hi - lo < 1e-14, "step {step}: a wrap bug would break the uniformity ({lo}..{hi})");
        assert!((f.u()[777] - u).abs() < 1e-12 && (f.v()[777] - v).abs() < 1e-12, "step {step}");
    }
}

/// The production step on the actual grid against the independently written
/// staged step, for many steps and several regimes.
#[test]
fn production_matches_the_independent_step_on_the_actual_grid() {
    for (f, k, du, r, seed) in
        [(0.035, 0.060, 0.16, 0.5, 2026u16), (0.022, 0.051, 0.24, 0.75, 7), (0.08, 0.045, 0.08, 0.25, 65_535), (0.014, 0.054, 0.2, 0.3, 0)]
    {
        let (c, oc) = chem(f, k, du, r);
        let mut field = Field::new(seed);
        let mut reference = field_grid(&field);
        let mut worst = 0.0f64;
        for _ in 0..40 {
            field.step(&c).unwrap();
            reference = common::split_step(&reference, &oc, DT);
            worst = worst.max(max_abs(field.u(), &reference.u)).max(max_abs(field.v(), &reference.v));
        }
        assert!(worst < 1e-13, "F {f} k {k}: {worst:e}");
        assert_eq!(field.steps(), 40);
        assert_eq!(field.model_time(), 20.0);
    }
}

/// Isolated stages: diffusion conserves the mass of each species, the
/// transfer conserves u + v in every cell, and the feed obeys
/// `S' ≤ N²(1 − a) + a·S`.
#[test]
fn mass_in_each_stage() {
    let start = Field::new(4242);
    let g = field_grid(&start);
    // Diffusion only.
    let c = Chemistry { feed: 0.0, kill: 0.0, du: 0.24, dv: 0.18 };
    let mut zero_v = g.clone();
    zero_v.v.fill(0.0);
    let out = production(&zero_v, &c, DT);
    assert!((out.u.iter().sum::<f64>() - zero_v.u.iter().sum::<f64>()).abs() < 1e-9);
    let mut zero_u = g.clone();
    zero_u.u.fill(0.0);
    let out = production(&zero_u, &c, DT);
    assert!((out.v.iter().sum::<f64>() - zero_u.v.iter().sum::<f64>()).abs() < 1e-9);
    assert!(out.u.iter().all(|u| *u == 0.0));
    // Reaction only: per-cell conservation.
    let c = Chemistry { feed: 0.0, kill: 0.0, du: 0.0, dv: 0.0 };
    let out = production(&g, &c, DT);
    for i in 0..CELLS {
        assert!((out.u[i] + out.v[i] - (g.u[i] + g.v[i])).abs() < 1e-15);
        assert!(out.u[i] <= g.u[i] && out.v[i] >= g.v[i]);
    }
    // Everything: the mass bound of the feed stage.
    let (c, _) = chem(0.035, 0.060, 0.16, 0.5);
    let a = (-0.035f64 * DT).exp();
    let mut grid = g;
    for _ in 0..500 {
        let s = grid.mass();
        grid = production(&grid, &c, DT);
        assert!(grid.mass() <= CELLS as f64 * (1.0 - a) + a * s + 1e-9);
        assert!(grid.mass() <= CELLS as f64 + 1e-9);
    }
}

/// Positivity, the envelope and no solver fault over the whole admitted
/// domain: every corner and the centre of (F, k, Du, R), several seeds,
/// long enough for patterns to form or die.
#[test]
fn the_admitted_domain_never_faults_or_leaves_the_envelope() {
    let mut cases = 0;
    let mut regimes = Vec::new();
    for f in [0.01, 0.045, 0.08] {
        for k in [0.045, 0.06, 0.075] {
            for du in [0.08, 0.24] {
                for r in [0.25, 0.75] {
                    for seed in [0u16, 2026, 65_535] {
                        let c = Chemistry::new(f, k, du, r);
                        let mut field = Field::new(seed);
                        for step in 0..1500 {
                            assert!(field.step(&c).is_ok(), "F {f} k {k} Du {du} R {r} seed {seed} step {step}: {:?}", field.fault());
                        }
                        let sums = check(field.u(), field.v()).unwrap();
                        assert!(sums.u_min >= 0.0 && sums.v_min >= 0.0 && sums.u_max <= U_MAX && sums.mass <= MASS_MAX);
                        assert!(sums.mass <= CELLS as f64 * (1.0 + 1e-12), "mass never exceeds N²: {}", sums.mass);
                        assert_eq!(field.faults(), 0);
                        if seed == 2026 && du == 0.24 && r == 0.25 {
                            regimes.push((f, k, field.stats().var_v.sqrt()));
                        }
                        cases += 1;
                    }
                }
            }
        }
    }
    assert_eq!(cases, 108);
    // The domain holds both living and dead outcomes (a settled field is not a fault).
    assert!(regimes.iter().any(|r| r.2 > 0.05), "{regimes:?}");
    assert!(regimes.iter().any(|r| r.2 < 1e-6), "{regimes:?}");
}

/// Step halving against the unsplit system integrated by RK4 at dt = 1/32
/// (TDD §3.2): the split is first order, and at the instrument's dt = ½ the
/// error at T = 5 is inside the prototype targets.
#[test]
fn step_halving_converges_at_first_order_to_the_rk4_reference() {
    let mut report = String::new();
    for (f, k, du, r, seed) in [
        (0.035, 0.060, 0.16, 0.5, 2026u16),
        (0.030, 0.057, 0.16, 0.5, 7),
        (0.022, 0.051, 0.16, 0.5, 4242),
        (0.060, 0.062, 0.16, 0.5, 2026),
        (0.014, 0.054, 0.16, 0.5, 2026),
        (0.08, 0.045, 0.24, 0.75, 2026),
        (0.01, 0.075, 0.08, 0.25, 65_535),
        (0.045, 0.045, 0.24, 0.25, 1),
    ] {
        let (c, oc) = chem(f, k, du, r);
        let start = common::initial_field(seed, N);
        let horizon = 5.0;
        let mut reference = start.clone();
        let fine = 1.0 / 32.0;
        for _ in 0..(horizon / fine) as usize {
            reference = common::rk4_step(&reference, &oc, fine);
        }
        // RK4 at 1/64 agrees with RK4 at 1/32 far below the errors measured here.
        let mut finer = start.clone();
        for _ in 0..(horizon * 64.0) as usize {
            finer = common::rk4_step(&finer, &oc, 1.0 / 64.0);
        }
        assert!(common::joint_l2(&reference, &finer) < 1e-7, "the reference itself is converged");
        let mut errors = Vec::new();
        for dt in [0.5, 0.25, 0.125, 0.0625] {
            let mut g = start.clone();
            for _ in 0..(horizon / dt) as usize {
                g = production(&g, &c, dt);
            }
            errors.push((
                common::joint_l2(&g, &reference),
                common::relative_l2(&g.u, &reference.u),
                common::relative_l2(&g.v, &reference.v),
            ));
        }
        report +=
            &format!("F {f} k {k} Du {du} R {r} seed {seed}: joint/U/V at dt 0.5 {:.5}/{:.5}/{:.5}", errors[0].0, errors[0].1, errors[0].2);
        report += &format!(", V at 0.25 {:.5}, 0.125 {:.5}, 0.0625 {:.5}\n", errors[1].2, errors[2].2, errors[3].2);
        // The prototype targets at the instrument's own step.
        assert!(errors[0].0 <= 0.10, "joint error at dt 0.5: {}\n{report}", errors[0].0);
        assert!(errors[0].2 <= 0.20, "V error at dt 0.5: {}\n{report}", errors[0].2);
        // First order: halving the step halves the error (ratios 1.6 … 2.4).
        for w in errors.windows(2) {
            for (coarse, fine) in [(w[0].0, w[1].0), (w[0].2, w[1].2)] {
                if fine > 1e-9 {
                    let ratio = coarse / fine;
                    assert!((1.6..=2.4).contains(&ratio), "observed order: ratio {ratio}\n{report}");
                }
            }
        }
    }
    println!("{report}");
}

/// The seed hash is SplitMix64, and the initial field is the brute-force
/// field of the TDD: six smooth patches, total mass N², ready at once.
#[test]
fn the_initial_field_is_the_seeded_reference() {
    let mut reference_rng = common::SplitMix(2026);
    for index in 0..40 {
        let want = reference_rng.next();
        assert_eq!(splitmix64(2026, index), want, "indexed access equals the sequential generator");
        assert_eq!(unit(want), (want >> 11) as f64 / 9_007_199_254_740_992.0);
    }
    for seed in [0u16, 1, 2026, 4242, 31_337, 65_535] {
        let field = Field::new(seed);
        let reference = common::initial_field(seed, N);
        assert!(max_abs(field.u(), &reference.u) < 1e-14, "seed {seed}");
        assert!(max_abs(field.v(), &reference.v) < 1e-14, "seed {seed}");
        let stats = field.stats();
        assert!((stats.mass - CELLS as f64).abs() < 1e-9, "total mass is N²: {}", stats.mass);
        assert!(stats.var_v.sqrt() > 0.05, "a nontrivial field at once: std(v) {}", stats.var_v.sqrt());
        let sums = check(field.u(), field.v()).unwrap();
        assert!(sums.v_max <= 0.5 && sums.v_max > 0.45 && sums.u_min >= 0.5 && sums.u_max == 1.0);
        // Each of the six patches is there: v peaks near its centre.
        for p in patches(seed) {
            let (x, y) = (p.x.round() as usize % N, p.y.round() as usize % N);
            assert!(field.v()[y * N + x] > 0.4, "seed {seed}: patch at ({}, {})", p.x, p.y);
        }
        // Smooth: no cell differs from a neighbour by more than the cosine's steepest step.
        for y in 0..N {
            for x in 0..N {
                let d = (field.v()[y * N + x] - field.v()[y * N + (x + 1) % N]).abs();
                assert!(d < 0.5 * std::f64::consts::PI / 4.0 / 2.0 + 1e-9, "seed {seed}: jump {d}");
            }
        }
        assert_eq!(field.u(), Field::new(seed).u(), "the same seed gives the same bits");
        assert_eq!(field.seed(), seed);
        assert_eq!((field.steps(), field.model_time()), (0, 0.0));
    }
    let (a, b) = (Field::new(2026), Field::new(2027));
    assert!(max_abs(a.v(), b.v()) > 0.1, "another seed is another field");
    // Reseeding an evolved field gives exactly the fresh field, with no warm-up.
    let (c, _) = chem(0.035, 0.060, 0.16, 0.5);
    let mut f = Field::new(9);
    for _ in 0..300 {
        f.step(&c).unwrap();
    }
    f.reseed(2026);
    assert_eq!(f.u(), a.u());
    assert_eq!(f.v(), a.v());
    assert_eq!(f.steps(), 0);
}

/// The regimes of the design's preliminary experiment, with the production
/// solver and the real seed mixer: evolving, settled, and extinct fields.
#[test]
fn varied_regimes_including_extinction() {
    let run = |f: f64, k: f64, seed: u16| {
        let c = Chemistry::new(f, k, 0.16, 0.5);
        let mut field = Field::new(seed);
        let mut out = Vec::new();
        for t in [60.0, 300.0, 900.0, 1800.0] {
            while field.model_time() < t {
                field.step(&c).unwrap();
            }
            let s = field.stats();
            out.push((s.var_v.sqrt(), s.mass / CELLS as f64));
        }
        (out, field)
    };
    for seed in [2026u16, 7, 4242] {
        // Evolving: the pattern is still changing between t = 900 and t = 1800.
        let (a, _) = run(0.035, 0.060, seed);
        assert!(a.iter().all(|s| s.0 > 0.07 && s.0 < 0.13), "seed {seed}: {a:?}");
        assert!((a[3].0 - a[2].0).abs() > 0.005, "seed {seed}: still evolving: {a:?}");
        // Substantial contrast that settles.
        let (b, _) = run(0.030, 0.057, seed);
        assert!(b.iter().all(|s| s.0 > 0.09), "seed {seed}: {b:?}");
        // A settling pattern: the statistics stop moving.
        let (c, _) = run(0.060, 0.062, seed);
        assert!((c[3].0 - c[2].0).abs() < 1e-4 && c[3].0 > 0.05, "seed {seed}: {c:?}");
        // Extinction: alive at t = 60, gone by t = 900, and exactly u = 1, v = 0 in the end.
        let (d, field) = run(0.014, 0.054, seed);
        assert!(d[0].0 > 0.1 && d[1].0 < 1e-3 && d[2].0 < 1e-12, "seed {seed}: {d:?}");
        assert!((d[3].1 - 1.0).abs() < 1e-9, "the reactant is restored: {d:?}");
        assert_eq!(field.faults(), 0, "extinction is not a fault");
        for row in [&a, &b, &c, &d] {
            assert!(row.iter().all(|s| s.1 <= 1.0 + 1e-12), "mass per cell stays at or below 1");
        }
    }
}

/// An extinct field decays to exact zero through the floor instead of
/// through the subnormal range, and the floor is the only thing that ever
/// rounds a value down.
#[test]
fn an_extinct_field_reaches_exact_zero_without_subnormals() {
    let c = Chemistry::new(0.014, 0.054, 0.16, 0.5);
    let mut field = Field::new(2026);
    let mut smallest_positive = f64::MAX;
    for _ in 0..30_000 {
        field.step(&c).unwrap();
        for v in field.v() {
            assert!(!v.is_subnormal());
            if *v > 0.0 {
                smallest_positive = smallest_positive.min(*v);
            }
        }
    }
    assert!(field.v().iter().all(|v| *v == 0.0), "v is exactly zero in the end");
    assert!(smallest_positive >= V_FLOOR, "nothing positive below the floor was ever kept: {smallest_positive:e}");
    assert!(field.u().iter().all(|u| (*u - 1.0).abs() < 1e-12));
    // The floor is far below anything a living field holds.
    let c = Chemistry::new(0.035, 0.060, 0.16, 0.5);
    let mut alive = Field::new(2026);
    for _ in 0..2000 {
        alive.step(&c).unwrap();
    }
    assert!(alive.stats().var_v.sqrt() > 0.05);
}

/// The envelope check itself.
#[test]
fn the_envelope_check_names_each_violation() {
    let (u, v) = (vec![1.0; CELLS], vec![0.0; CELLS]);
    let sums = check(&u, &v).unwrap();
    assert_eq!((sums.mass, sums.u_min, sums.u_max, sums.v_min, sums.v_max), (CELLS as f64, 1.0, 1.0, 0.0, 0.0));
    let with = |which: usize, index: usize, value: f64| {
        let (mut u, mut v) = (vec![0.5; CELLS], vec![0.1; CELLS]);
        if which == 0 {
            u[index] = value;
        } else {
            v[index] = value;
        }
        check(&u, &v)
    };
    for index in [0, 1, 7, 8, 2049, CELLS - 1] {
        assert_eq!(with(0, index, f64::NAN), Err(Violation::NonFinite));
        assert_eq!(with(1, index, f64::INFINITY), Err(Violation::NonFinite));
        assert_eq!(with(1, index, f64::NEG_INFINITY), Err(Violation::NonFinite));
        assert_eq!(with(0, index, -1e-12), Err(Violation::Negative));
        assert_eq!(with(1, index, -1e-300), Err(Violation::Negative));
        assert_eq!(with(0, index, 1.0 + 2e-9), Err(Violation::UAboveOne));
        assert_eq!(with(1, index, 5000.0), Err(Violation::Mass));
        assert!(with(0, index, 1.0 + 0.5e-9).is_ok(), "rounding room above 1");
        assert!(with(1, index, 3.0).is_ok(), "v above 1 is admitted");
    }
    // Too much mass spread thinly: no single value is out of range.
    let (u, v) = (vec![1.0; CELLS], vec![1e-6; CELLS]);
    assert_eq!(check(&u, &v), Err(Violation::Mass));
}

/// A refused candidate changes nothing: the last good field stays bit for
/// bit, the fault is latched and counted, evolution is paused, the pending
/// injection is dropped, and only a deliberate reseed or reset clears it.
#[test]
fn a_fault_keeps_the_last_good_field_and_pauses() {
    let (c, _) = chem(0.035, 0.060, 0.16, 0.5);
    let mut field = Field::new(2026);
    for _ in 0..25 {
        field.step(&c).unwrap();
    }
    let (good_u, good_v, steps) = (field.u().to_vec(), field.v().to_vec(), field.steps());
    field.inject(60, 1.0, 1.0, 6, 0);
    assert!(field.pending().any());
    field.poison();
    assert_eq!(field.step(&c), Err(Violation::NonFinite));
    assert_eq!(field.u(), &good_u[..], "the committed field is untouched");
    assert_eq!(field.v(), &good_v[..]);
    assert_eq!((field.fault(), field.faults(), field.steps()), (Some(Violation::NonFinite), 1, steps));
    assert!(!field.pending().any(), "the pending injection is dropped");
    // Paused: later steps are refused without touching anything, and are not new faults.
    for _ in 0..5 {
        assert_eq!(field.step(&c), Err(Violation::NonFinite));
    }
    assert_eq!(field.faults(), 1);
    assert_eq!(field.v(), &good_v[..]);
    // A paused field takes no injection.
    field.inject(60, 1.0, 1.0, 6, 0);
    assert!(!field.apply_pending());
    assert_eq!(field.v(), &good_v[..]);
    assert!(field.u().iter().chain(field.v().iter()).all(|x| x.is_finite()), "what is kept is finite");
    // A deliberate reseed clears the latch and evolution resumes; the count stays.
    field.reseed(2026);
    assert_eq!((field.fault(), field.faults()), (None, 1));
    assert!(field.step(&c).is_ok());
    // A reset forgets the count as well.
    field.reset(2026);
    assert_eq!(field.faults(), 0);
    assert_eq!(field.v(), Field::new(2026).v());
}
