//! The field's clock (TDD §3.4): counted in processed audio samples and
//! nothing else.
//!
//! An integer accumulator starts at 0. Every host sample adds 60; when it
//! reaches the sample rate, the rate is subtracted and the field ticks. So
//! there are exactly 60 ticks per `f_s` samples, at most one per sample,
//! their spacing varies by at most one sample where `f_s/60` is not whole,
//! and none of it depends on how a host cuts the timeline into blocks.
//!
//! Each tick adds `Rate/(60·dt)` to a fractional step credit and runs
//! `⌊credit⌋` substeps (at most 16), carrying the remainder.

use super::{DT, MAX_STEPS, TICK_HZ};

/// Lowest and highest admitted sample rate in hertz (whole numbers only).
pub const MIN_SAMPLE_RATE: u32 = 32_000;
pub const MAX_SAMPLE_RATE: u32 = 192_000;

/// The sample-counted tick clock and the fractional step budget.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clock {
    rate: u32,
    acc: u32,
    credit: f64,
}

impl Clock {
    /// `sample_rate` is a whole number of hertz in 32 000…192 000.
    pub fn new(sample_rate: u32) -> Clock {
        Clock { rate: sample_rate.clamp(MIN_SAMPLE_RATE, MAX_SAMPLE_RATE), acc: 0, credit: 0.0 }
    }

    /// One host sample. `true` if the field ticks on this sample.
    #[inline(always)]
    pub fn advance(&mut self) -> bool {
        self.acc += TICK_HZ;
        if self.acc >= self.rate {
            self.acc -= self.rate;
            true
        } else {
            false
        }
    }

    /// Samples from the tick that just happened to the next one:
    /// `⌈(f_s − acc)/60⌉`. Only meaningful right after [`advance`](Self::advance)
    /// returned `true` (or on a fresh clock, where it is the time to the
    /// first tick).
    #[inline]
    pub fn interval(&self) -> u32 {
        (self.rate - self.acc).div_ceil(TICK_HZ)
    }

    /// Adds one tick's worth of model time at `rate` (model-time units per
    /// second) to the credit and takes the whole substeps out of it: at
    /// most [`MAX_STEPS`]. With an admitted rate (≤ 480) the credit never
    /// holds a whole step afterwards; a larger request is cut to the cap
    /// and the excess is dropped, never queued.
    #[inline]
    pub fn take_steps(&mut self, rate: f64) -> u32 {
        // Nothing to add for a rate of zero; a rate that is not a number (never
        // produced by the engine's smoother) must not poison the credit.
        if !(rate > 0.0) {
            return 0;
        }
        self.credit += rate / (TICK_HZ as f64 * DT);
        let mut steps = 0u32;
        while self.credit >= 1.0 && steps < MAX_STEPS {
            self.credit -= 1.0;
            steps += 1;
        }
        if self.credit >= 1.0 {
            self.credit = 0.0;
        }
        steps
    }

    /// The fractional step credit, `0 ≤ credit < 1`.
    #[inline]
    pub fn credit(&self) -> f64 {
        self.credit
    }

    /// The accumulator, `0 ≤ acc < f_s`.
    #[inline]
    pub fn accumulator(&self) -> u32 {
        self.acc
    }

    /// Reseed, state load, fault recovery: the step credit starts over. The
    /// tick phase is kept.
    #[inline]
    pub fn clear_credit(&mut self) {
        self.credit = 0.0;
    }

    /// Host reset: the tick phase and the credit start over.
    #[inline]
    pub fn reset(&mut self) {
        self.acc = 0;
        self.credit = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sixty_ticks_per_second_at_every_rate_with_jitter_of_one_sample() {
        for fs in [32_000u32, 44_100, 48_000, 88_200, 96_000, 176_400, 192_000, 50_000, 44_101] {
            let mut c = Clock::new(fs);
            assert_eq!(c.interval(), fs.div_ceil(60), "time to the first tick");
            let (mut ticks, mut last, mut spans) = (0u32, None::<u32>, Vec::new());
            for n in 0..fs * 3 {
                if c.advance() {
                    ticks += 1;
                    let predicted = c.interval();
                    if let Some(l) = last {
                        spans.push(n - l);
                    }
                    last = Some(n);
                    // The interval predicted at a tick is the distance to the next one.
                    let mut probe = c;
                    let mut k = 0;
                    loop {
                        k += 1;
                        if probe.advance() {
                            break;
                        }
                    }
                    assert_eq!(k, predicted);
                }
            }
            assert_eq!(ticks, 180, "{fs}");
            let (lo, hi) = (*spans.iter().min().unwrap(), *spans.iter().max().unwrap());
            assert!(hi - lo <= 1 && lo == fs / 60, "{fs}: {lo}..{hi}");
            assert_eq!(c.accumulator(), 0, "three whole seconds end on the tick phase they started on");
        }
    }

    #[test]
    fn step_credit_is_exact_bounded_and_carries_the_fraction() {
        let mut c = Clock::new(48_000);
        // 480 t/s: exactly 16 substeps every tick.
        for _ in 0..100 {
            assert_eq!(c.take_steps(480.0), 16);
        }
        assert_eq!(c.credit(), 0.0);
        // 180 t/s: 6 per tick. 15 t/s: one every other tick.
        assert_eq!(c.take_steps(180.0), 6);
        let got: Vec<u32> = (0..6).map(|_| c.take_steps(15.0)).collect();
        assert_eq!(got, vec![0, 1, 0, 1, 0, 1]);
        // 0 pauses and keeps the fraction.
        c.take_steps(7.5);
        let credit = c.credit();
        assert_eq!(c.take_steps(0.0), 0);
        assert_eq!(c.credit(), credit);
        // Neither does a rate that is not a number, or a negative one.
        assert_eq!(c.take_steps(f64::NAN), 0);
        assert_eq!(c.take_steps(-5.0), 0);
        assert_eq!(c.credit(), credit);
        // Over a second the executed steps match the rate.
        let mut c = Clock::new(48_000);
        let total: u32 = (0..60).map(|_| c.take_steps(100.0)).sum();
        assert!((total as f64 * DT - 100.0).abs() <= DT, "{total}");
        // Beyond the admitted range: capped, and no backlog is kept.
        let mut c = Clock::new(48_000);
        assert_eq!(c.take_steps(5_000.0), 16);
        assert!(c.credit() < 1.0);
        assert_eq!(c.take_steps(0.0), 0);
        c.take_steps(10.0);
        c.clear_credit();
        assert_eq!(c.credit(), 0.0);
    }
}
