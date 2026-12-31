//! The factory patches: fixed parameter data, no randomness, nothing that
//! needs another plugin.
//!
//! Each patch lists only what differs from the schema defaults. The
//! chemistry of each was chosen from a survey of the production solver
//! (`cargo xtask survey`, ADR 0004): which Feed/Kill regions keep changing,
//! which settle into stripes or spots, which fill the field, which die. The
//! levels were balanced by measurement (`cargo xtask listen`): the
//! A-weighted level of single notes at velocity 0.8.
//!
//! The owner's first listening found the presets of the first version
//! static and alike (ADR 0006). Every one now moves by one or more of the
//! motion controls, chosen with `mor_core::analysis::evolution` on one note
//! held for a minute (`cargo run --release -p morphogenesis-core --example
//! motion`); `mor11_factory` holds the result.
//!
//! `docs/USER_GUIDE.md` describes how to play them and
//! `docs/verification/listening-manifest.md` records what was measured.
//! **Nobody has listened to this set yet**: the names are directions, not
//! promises (TDD §9, MOR-15).

use crate::params::{Mode, ParamId, ParamValues, DESCRIPTORS, PARAM_COUNT};
use crate::state::Preset;
use crate::world::WORLDS;

/// One factory patch.
#[derive(Clone, Copy, Debug)]
pub struct FactoryPreset {
    pub name: &'static str,
    /// What it is and how to play it.
    pub description: &'static str,
    /// The parameters that differ from the defaults, plain units.
    pub changes: &'static [(ParamId, f64)],
}

impl FactoryPreset {
    /// The complete patch: the schema defaults with this preset's changes.
    pub fn values(&self) -> ParamValues {
        let mut v = ParamValues(std::array::from_fn::<f64, PARAM_COUNT, _>(|i| DESCRIPTORS[i].default));
        for (id, plain) in self.changes {
            v.0[id.index()] = *plain;
        }
        v
    }

    pub fn to_preset(&self) -> Preset {
        Preset { name: self.name.to_owned(), description: self.description.to_owned(), params: self.values() }
    }

    /// The engine the preset plays.
    pub fn mode(&self) -> Mode {
        self.values().mode()
    }

    /// The world the preset plays, or 0 when it plays one of the three engines.
    pub fn world(&self) -> usize {
        self.values().world()
    }
}

/// The factory, world or diagnostic patch called `name` (exact match).
pub fn find(name: &str) -> Option<&'static FactoryPreset> {
    FACTORY.iter().chain(WORLD.iter()).chain(DIAGNOSTIC.iter()).find(|p| p.name == name)
}

/// Presets in the editor's menu: the factory patches, then the worlds.
pub const MENU_COUNT: usize = FACTORY_COUNT + WORLDS;

/// Preset `index` of the editor's menu.
pub fn menu(index: usize) -> Option<&'static FactoryPreset> {
    FACTORY.get(index).or_else(|| WORLD.get(index.checked_sub(FACTORY_COUNT)?))
}

use ParamId as P;

const SCAN: f64 = 0.0;
const SPECTRUM: f64 = 1.0;
const COLONY: f64 = 2.0;
const FIGURE_EIGHT: f64 = 1.0;
const TREFOIL: f64 = 2.0;

/// Number of factory patches.
pub const FACTORY_COUNT: usize = 18;

/// The factory patches, in menu order: six per engine.
pub static FACTORY: [FactoryPreset; FACTORY_COUNT] = [
    // ---- Scan: a path through the field is the waveform ----
    FactoryPreset {
        name: "Bioluminescence",
        description: "Scan. A wide-diffusion field read on a small circle that wanders and breathes through the depletion of U: few, low harmonics that keep regrouping, a warm pad that brightens and darkens over about a quarter of a minute. Slow attack; play chords in the middle of the keyboard.",
        changes: &[
            (P::Mode, SCAN),
            (P::DiffusionU, 0.24),
            (P::Evolution, 120.0),
            (P::FieldBlend, 0.3),
            (P::ScanRadius, 0.2),
            (P::Width, 0.5),
            (P::Anchor, 0.1),
            (P::Attack, 300.0),
            (P::Release, 2000.0),
            (P::OutputDb, 0.0),
            (P::MotionRate, 0.06),
            (P::DriftKill, 0.3),
            (P::ScanOrbit, 0.5),
            (P::ScanBreathe, 0.5),
        ],
    },
    FactoryPreset {
        name: "Living Reed",
        description: "Scan. A small figure eight that turns slowly over settling stripes and bends towards the three-lobed trace and back: a nasal lead whose vowel keeps moving, with a quick attack and a little of the pitch anchor. For the lower half of the keyboard.",
        changes: &[
            (P::Mode, SCAN),
            (P::Feed, 0.030),
            (P::Kill, 0.057),
            (P::Evolution, 60.0),
            (P::ScanPath, FIGURE_EIGHT),
            (P::ScanRadius, 0.15),
            (P::Width, 0.2),
            (P::Anchor, 0.15),
            (P::Attack, 15.0),
            (P::OutputDb, 0.0),
            (P::MotionRate, 0.08),
            (P::ScanOrbit, 0.2),
            (P::ScanSpin, 0.6),
            (P::ScanMorph, 0.3),
        ],
    },
    FactoryPreset {
        name: "Labyrinth Choir",
        description: "Scan, field only (no anchor). The three-lobed path drifts across a labyrinth of wide stripes while a second probe half the field away bends what it reads; left and right are far apart. A dense, bright, slowly shifting sustained sound; its pitch is carried by upper harmonics. Slow attack and release; hold notes.",
        changes: &[
            (P::Mode, SCAN),
            (P::Feed, 0.042),
            (P::Kill, 0.059),
            (P::DiffusionU, 0.24),
            (P::FieldBlend, 0.2),
            (P::ScanPath, TREFOIL),
            (P::ScanRadius, 0.22),
            (P::Width, 0.8),
            (P::Anchor, 0.0),
            (P::Attack, 600.0),
            (P::Release, 2500.0),
            (P::OutputDb, 3.0),
            (P::MotionRate, 0.04),
            (P::ScanOrbit, 0.4),
            (P::ScanSpin, 0.3),
            (P::ScanMorph, 0.5),
            (P::ProbeCross, 0.25),
        ],
    },
    FactoryPreset {
        name: "Blooming Glass",
        description: "Scan. Sparse, sharp spots read on a large wandering circle through the product V: a waveform of narrow spikes, struck and decaying to a quiet sustain. Notes inject strongly, and a held note keeps planting spots around its key: the instrument remembers what was played, and the tone follows.",
        changes: &[
            (P::Mode, SCAN),
            (P::Feed, 0.038),
            (P::Kill, 0.062),
            (P::Injection, 0.8),
            (P::FieldBlend, 1.0),
            (P::ScanRadius, 0.4),
            (P::Anchor, 0.05),
            (P::Attack, 4.0),
            (P::Decay, 1200.0),
            (P::Sustain, 0.4),
            (P::Release, 3000.0),
            (P::OutputDb, 1.0),
            (P::MotionRate, 0.1),
            (P::ScanOrbit, 0.3),
            (P::ScanBreathe, 0.3),
            (P::DisturbRate, 1.5),
        ],
    },
    FactoryPreset {
        name: "Pulsing Coral",
        description: "Scan. A field that swells and collapses by itself (low Feed and Kill), read on a very small breathing circle: a round bass whose tone and level pulse irregularly every few seconds, with a quarter of the pitch anchor to hold the note through the quiet moments. Play below middle C.",
        changes: &[
            (P::Mode, SCAN),
            (P::Feed, 0.020),
            (P::Kill, 0.0465),
            (P::Evolution, 240.0),
            (P::FieldBlend, 0.5),
            (P::ScanRadius, 0.12),
            (P::Width, 0.15),
            (P::Anchor, 0.25),
            (P::Attack, 8.0),
            (P::OutputDb, 3.0),
            (P::MotionRate, 0.11),
            (P::ScanBreathe, 0.5),
        ],
    },
    FactoryPreset {
        name: "Rupture",
        description: "Scan, field only. The fastest chemistry in its most restless region; the three-lobed path at nearly full size spins, bends, roams and is cross-read by the second probe at full depth, full width. A harsh, unstable drone that does not repeat. Long attack and release; hold one or two low notes and let it run.",
        changes: &[
            (P::Mode, SCAN),
            (P::Feed, 0.014),
            (P::Kill, 0.049),
            (P::Evolution, 480.0),
            (P::FieldBlend, 0.8),
            (P::ScanPath, TREFOIL),
            (P::ScanRadius, 0.40),
            (P::Width, 1.0),
            (P::Anchor, 0.0),
            (P::Attack, 800.0),
            (P::Release, 4000.0),
            (P::OutputDb, 2.0),
            (P::MotionRate, 0.3),
            (P::ScanOrbit, 0.7),
            (P::ScanSpin, 1.0),
            (P::ScanMorph, 1.0),
            (P::ProbeCross, 1.0),
        ],
    },
    // ---- Spectrum: the field's spatial spectrum is the harmonic spectrum ----
    FactoryPreset {
        name: "Harmonic Garden",
        description: "Spectrum. The default field heard along one direction that turns slowly, while its structures swell and shrink: an organ whose registration keeps changing, tilted towards the low harmonics, with some pitch anchor. It also changes as the pattern forms and whenever notes disturb it.",
        changes: &[
            (P::Mode, SPECTRUM),
            (P::SpectralTilt, 0.6),
            (P::Anchor, 0.15),
            (P::Attack, 60.0),
            (P::OutputDb, 4.0),
            (P::MotionRate, 0.05),
            (P::DriftDiffusion, 0.6),
            (P::SpectrumFocus, 1.0),
            (P::SpectrumSpin, 0.6),
        ],
    },
    FactoryPreset {
        name: "Ionic Cathedral",
        description: "Spectrum. Small isolated spots, heard along a turning direction, untilted and wide (left and right listen 36 degrees to either side): many upper partials that fade in and out one by one. A held note plants a new spot every second. Slow attack, very long release.",
        changes: &[
            (P::Mode, SPECTRUM),
            (P::Feed, 0.034),
            (P::Kill, 0.063),
            (P::DiffusionU, 0.08),
            (P::SpectralTilt, 0.0),
            (P::Width, 0.8),
            (P::Anchor, 0.1),
            (P::Attack, 500.0),
            (P::Release, 4000.0),
            (P::OutputDb, 4.0),
            (P::MotionRate, 0.05),
            (P::SpectrumFocus, 1.0),
            (P::SpectrumSpin, 0.7),
            (P::DisturbRate, 1.0),
        ],
    },
    FactoryPreset {
        name: "Cellular Mist",
        description: "Spectrum. Small, still spots under a steep tilt, heard along a direction that turns very slowly: a soft, hollow pad that takes half a minute to become something else. The quietest preset; it is at full Output.",
        changes: &[
            (P::Mode, SPECTRUM),
            (P::Feed, 0.042),
            (P::Kill, 0.063),
            (P::SpectralTilt, 0.9),
            (P::Width, 0.6),
            (P::Anchor, 0.05),
            (P::Attack, 900.0),
            (P::Release, 3000.0),
            (P::OutputDb, 6.0),
            (P::MotionRate, 0.03),
            (P::DriftFeed, 0.2),
            (P::SpectrumFocus, 0.8),
            (P::SpectrumSpin, 0.4),
        ],
    },
    FactoryPreset {
        name: "Prismatic Colony",
        description: "Spectrum, field only. A restless field at full width, left and right listening at right angles to each other along a quickly turning direction: the harmonics on the two sides rise and fall independently. A shimmer for held chords in the upper half of the keyboard.",
        changes: &[
            (P::Mode, SPECTRUM),
            (P::Feed, 0.018),
            (P::Kill, 0.051),
            (P::Evolution, 300.0),
            (P::SpectralTilt, 0.2),
            (P::Width, 1.0),
            (P::Anchor, 0.0),
            (P::Attack, 200.0),
            (P::OutputDb, 3.0),
            (P::MotionRate, 0.2),
            (P::SpectrumFocus, 1.0),
            (P::SpectrumSpin, 1.0),
        ],
    },
    FactoryPreset {
        name: "Chemical Organ",
        description: "Spectrum. Firm stripes at a very slow rate, a fast attack, a short release and a fifth of pitch anchor: a set of partials for playing keys. The stops change gently over ten seconds or so as the listening direction turns and Feed drifts; notes wear the field.",
        changes: &[
            (P::Mode, SPECTRUM),
            (P::Feed, 0.050),
            (P::Kill, 0.059),
            (P::Evolution, 30.0),
            (P::SpectralTilt, 0.3),
            (P::Anchor, 0.2),
            (P::Attack, 6.0),
            (P::Release, 250.0),
            (P::OutputDb, 4.0),
            (P::MotionRate, 0.04),
            (P::DriftFeed, 0.3),
            (P::SpectrumFocus, 0.8),
            (P::SpectrumSpin, 0.4),
        ],
    },
    FactoryPreset {
        name: "Crystal Lattice",
        description: "Spectrum. Narrow diffusion makes small structures, which puts the power into high shells; the diffusion drifts, so the band of harmonics slides up and down while the listening direction turns. Bright and untilted; play in the lower half of the keyboard.",
        changes: &[
            (P::Mode, SPECTRUM),
            (P::Feed, 0.026),
            (P::Kill, 0.053),
            (P::DiffusionU, 0.12),
            (P::SpectralTilt, 0.0),
            (P::Anchor, 0.1),
            (P::Attack, 30.0),
            (P::OutputDb, 1.0),
            (P::MotionRate, 0.07),
            (P::DriftDiffusion, 0.5),
            (P::SpectrumFocus, 1.0),
            (P::SpectrumSpin, 0.5),
        ],
    },
    // ---- Colony: sixteen regions ring sixteen resonators ----
    FactoryPreset {
        name: "Spore Bells",
        description: "Colony, field only. A chemistry in which product dies out, so the field holds only what notes put there. A key plants a disc of product at its own place and, while it is held, one more a second further out along a spiral; each rings the partials of the region it lands in and fades with it. Two and a half seconds of ring, moderate inharmonicity. Different keys ring different partials.",
        changes: &[
            (P::Mode, COLONY),
            (P::Feed, 0.012),
            (P::Kill, 0.054),
            (P::DiffusionU, 0.22),
            (P::Evolution, 480.0),
            (P::Injection, 1.0),
            (P::InjectRadius, 6.0),
            (P::ColonyDecay, 2.5),
            (P::ColonyInharm, 0.4),
            (P::ColonyExcite, 1.0),
            (P::Anchor, 0.0),
            (P::Attack, 2.0),
            (P::Sustain, 1.0),
            (P::Release, 2500.0),
            (P::OutputDb, 6.0),
            (P::DisturbRate, 1.0),
        ],
    },
    FactoryPreset {
        name: "Metallic Habitat",
        description: "Colony, field only. Full inharmonicity over a field where product dies out: a held key plants three discs every two seconds, and each is a clang of the few stretched partials of its region, with a little over a second of ring. Chords fill more regions and ring more partials.",
        changes: &[
            (P::Mode, COLONY),
            (P::Feed, 0.014),
            (P::Kill, 0.053),
            (P::DiffusionU, 0.20),
            (P::Evolution, 480.0),
            (P::Injection, 1.0),
            (P::InjectRadius, 6.0),
            (P::ColonyDecay, 1.2),
            (P::ColonyInharm, 1.0),
            (P::ColonyExcite, 1.0),
            (P::Anchor, 0.0),
            (P::Attack, 2.0),
            (P::Sustain, 1.0),
            (P::Release, 1200.0),
            (P::OutputDb, 6.0),
            (P::DisturbRate, 1.5),
        ],
    },
    FactoryPreset {
        name: "Insectoid Cavern",
        description: "Colony, field only. A field that never settles while Feed swings under it, a third of a second of ring, nearly harmonic, full width: the sixteen partials flicker as their regions fill and empty, from different sides, and four disturbances a second keep stirring them.",
        changes: &[
            (P::Mode, COLONY),
            (P::Feed, 0.018),
            (P::Kill, 0.047),
            (P::Evolution, 480.0),
            (P::ColonyDecay, 0.3),
            (P::ColonyInharm, 0.15),
            (P::ColonyExcite, 1.0),
            (P::Width, 1.0),
            (P::Anchor, 0.0),
            (P::Attack, 5.0),
            (P::Sustain, 1.0),
            (P::OutputDb, 3.0),
            (P::MotionRate, 0.6),
            (P::DriftFeed, 0.6),
            (P::DisturbRate, 4.0),
        ],
    },
    FactoryPreset {
        name: "Glass Germination",
        description: "Colony, field only. Almost harmonic, three seconds of ring, on a field that keeps only what is planted: a held key seeds a new spot three times in two seconds, and each adds the harmonics of its region. The tone grows outward from the key's place and thins where spots die.",
        changes: &[
            (P::Mode, COLONY),
            (P::Feed, 0.010),
            (P::Kill, 0.052),
            (P::Evolution, 480.0),
            (P::Injection, 1.0),
            (P::InjectRadius, 6.0),
            (P::ColonyDecay, 3.0),
            (P::ColonyInharm, 0.05),
            (P::ColonyExcite, 1.0),
            (P::Width, 0.6),
            (P::Anchor, 0.0),
            (P::Attack, 2.0),
            (P::Sustain, 1.0),
            (P::Release, 3000.0),
            (P::OutputDb, 6.0),
            (P::DisturbRate, 1.5),
        ],
    },
    FactoryPreset {
        name: "Crumbling Shell",
        description: "Colony, field only. Full inharmonicity and a seventh of a second of ring over stripes that a drifting Kill keeps breaking, with the largest injection and eight disturbances a second while a key is down: a dry crackle that follows the field. Percussion on short notes.",
        changes: &[
            (P::Mode, COLONY),
            (P::Feed, 0.042),
            (P::Kill, 0.059),
            (P::Evolution, 480.0),
            (P::Injection, 1.0),
            (P::InjectRadius, 6.0),
            (P::ColonyDecay, 0.15),
            (P::ColonyInharm, 1.0),
            (P::ColonyExcite, 1.0),
            (P::Anchor, 0.0),
            (P::Attack, 2.0),
            (P::Sustain, 1.0),
            (P::Release, 150.0),
            (P::OutputDb, 6.0),
            (P::MotionRate, 0.6),
            (P::DriftKill, 0.7),
            (P::DisturbRate, 8.0),
        ],
    },
    FactoryPreset {
        name: "Symbiotic Pulse",
        description: "Colony, field only. A harmonic drone: sixteen harmonics with three and a half seconds of ring, fed by a field that swells and collapses as Kill drifts over half a minute. The level breathes with the field. Slow attack; hold low notes for a long time.",
        changes: &[
            (P::Mode, COLONY),
            (P::Feed, 0.022),
            (P::Kill, 0.0475),
            (P::Evolution, 480.0),
            (P::ColonyDecay, 3.5),
            (P::ColonyInharm, 0.0),
            (P::ColonyExcite, 1.0),
            (P::Width, 0.8),
            (P::Anchor, 0.0),
            (P::Attack, 400.0),
            (P::Sustain, 1.0),
            (P::Release, 3000.0),
            (P::OutputDb, 1.0),
            (P::MotionRate, 0.05),
            (P::DriftKill, 1.0),
            (P::DisturbRate, 2.0),
        ],
    },
];

/// What every world preset sets beside its world: Sustain 1 (a held key stays a note that is down), a Release
/// of four seconds and three decibels of room under the ceiling.
///
/// The Release is how long after a key the medium may still push the body (the body's own ring shortens the
/// moment the key goes up, whatever the Release). In the renders these presets come from, the medium pushed all
/// the time; in the instrument nothing sounds without a note, so it pushes across the gaps of a phrase and
/// stops four seconds after the last key.
macro_rules! world {
    ($index:expr, $description:expr) => {
        FactoryPreset {
            name: crate::world::NAMES[$index],
            description: $description,
            changes: &[(P::World, $index as f64), (P::Sustain, 1.0), (P::Release, 4000.0), (P::OutputDb, -3.0)],
        }
    };
}

/// One preset per world of the World engine (ADR 0009), in the engine's order: the ten scenes of the fifth
/// offline round the owner chose from (ADR 0008, `artifacts/excitable5/`), with those settings. Kept apart from
/// [`FACTORY`]: the eighteen classic presets and everything measured about them are unchanged.
///
/// The descriptions say what is simulated. **Nobody has listened to these in the plugin yet** (MOR-15).
pub static WORLD: [FactoryPreset; WORLDS] = [
    world!(
        1,
        "World. A membrane held along the walls of two rooms joined by two gaps; a note plucks it at the key's place and kicks an uneven excitable medium, which pushes the membrane where it fires (one step of the medium per sample on A2) while the membrane pushes back on it. One body: the last key tunes it. Short notes and repeated keys. Higher keys cost more processor time."
    ),
    world!(
        2,
        "World. Sixty-four ring strings in eight pitches of a just scale over the key, never plucked: the ring a note starts in the medium (600 steps a second) strums them as it passes. One body: the last key tunes it. Hold a note for seconds and leave room after it."
    ),
    world!(
        3,
        "World. The same sixty-four strings under a medium that starts with six broken fronts, which curl into spirals (400 steps a second) and strum without being played; notes add rings. The spirals grow from the Seed. Hold long notes."
    ),
    world!(
        4,
        "World. A stiff plate with almost no tension, plucked by the note and left to ring four seconds: partials crowded at the bottom and far apart at the top. The medium wakes under the hit and pushes back, at the key's pace. Hold a note for seconds and leave room after it. Higher keys cost more processor time."
    ),
    world!(
        5,
        "World. The same plate, never plucked: three pacemakers of different pace send rings through the medium (800 steps a second) and each front beats the plate while a note sounds, its release included. Hold long notes."
    ),
    world!(
        6,
        "World. A plucked membrane ringing three seconds while the note's ring crosses a slow medium (1200 steps a second). The medium does not push: where it is raised the membrane is seven times heavier, so its partials sink and return as the ring passes."
    ),
    world!(
        7,
        "World. A plucked membrane ringing four seconds over three pacemakers (800 steps a second). The medium does not push: each passing front damps the membrane under it, differently at the two pickups."
    ),
    world!(
        8,
        "World. A plucked membrane over a medium with two stable states: every note leaves the cells round its key raised for good, and raised cells weigh the membrane down eleven times. Each key played changes the drum for all that follow; a new Seed or reloading the preset clears it."
    ),
    world!(
        9,
        "World. A membrane that rings only a twentieth of a second, pushed twenty times harder by the medium (one step per sample on A2): what is heard is the medium's fronts themselves, for as long as a note sounds. Higher keys cost more processor time."
    ),
    world!(
        10,
        "World. A membrane that is never plucked, over three pacemakers in a medium at 150 steps a second: a ring takes seconds to cross the field and knocks on the membrane as it goes, while the three sources drift against each other. Hold long notes."
    ),
];

/// Reference and diagnostic patches. Not creative presets, not in the
/// editor's factory menu and not counted among them; the tools can render
/// them by name.
pub static DIAGNOSTIC: [FactoryPreset; 3] = [
    FactoryPreset {
        name: "Diagnostic: Default",
        description: "The schema defaults: Scan on the default field with a fifth of pitch anchor.",
        changes: &[],
    },
    FactoryPreset {
        name: "Diagnostic: Extinction",
        description: "Feed 0.014, Kill 0.054: the pattern dies within about two seconds and the field stays empty. Field only: the sound fades to exact silence. Notes inject, and what they put there dies too.",
        changes: &[(P::Feed, 0.014), (P::Kill, 0.054), (P::Anchor, 0.0)],
    },
    FactoryPreset {
        name: "Diagnostic: Anchor",
        description: "Pitch Anchor 1: the reference sine alone, whatever the field does.",
        changes: &[(P::Anchor, 1.0), (P::Velocity, 0.0), (P::OutputDb, 0.0)],
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::ParamValues;

    #[test]
    fn eighteen_distinct_valid_presets_six_per_engine() {
        assert_eq!(FACTORY.len(), 18);
        let mut per_mode = [0; 3];
        let mut names = std::collections::BTreeSet::new();
        let mut patches: Vec<ParamValues> = Vec::new();
        for p in FACTORY.iter().chain(WORLD.iter()).chain(DIAGNOSTIC.iter()) {
            let v = p.values();
            assert!(v.is_valid(), "{}: a value is out of range or fractional where it must be whole", p.name);
            assert!(names.insert(p.name), "{}: the name is used twice", p.name);
            assert!(crate::state::validate_name(p.name).is_ok() && crate::state::validate_description(p.description).is_ok(), "{}", p.name);
            assert!(!patches.contains(&v), "{}: the same patch as another preset", p.name);
            // Every change really is a change, and none is listed twice.
            let mut seen = std::collections::BTreeSet::new();
            for (id, plain) in p.changes {
                assert!(seen.insert(*id), "{}: {:?} is listed twice", p.name, id);
                assert!(id.desc().is_valid_plain(*plain), "{}: {:?} = {plain}", p.name, id);
            }
            assert_eq!(find(p.name).map(|f| f.name), Some(p.name));
            // The document round trip.
            let preset = p.to_preset();
            assert_eq!(crate::state::Preset::from_bytes(&preset.to_bytes()).unwrap(), preset);
            patches.push(v);
        }
        for p in FACTORY.iter() {
            per_mode[p.mode().index()] += 1;
            assert!(!p.name.starts_with("Diagnostic"));
            assert!(p.description.starts_with(p.mode().name()), "{}: the description names its engine first", p.name);
        }
        assert_eq!(per_mode, [6, 6, 6]);
        // At least half of the creative presets leave the sound to the field (TDD §9).
        let field_led = FACTORY.iter().filter(|p| p.values().get(P::Anchor) <= 0.1).count();
        assert!(field_led >= 9, "{field_led} presets with Anchor at or below 0.1");
        assert_eq!(field_led, 14);
        assert_eq!(FACTORY[0].name, "Bioluminescence");
        assert!(find("No such preset").is_none());
        // The classic presets leave the World engine off; each world has its preset, in the engine's order.
        assert!(FACTORY.iter().chain(DIAGNOSTIC.iter()).all(|p| p.world() == 0));
        for (i, p) in WORLD.iter().enumerate() {
            assert_eq!((p.world(), p.name), (i + 1, crate::world::NAMES[i + 1]));
            assert!(p.description.starts_with("World. "), "{}: the description names its engine first", p.name);
        }
        assert_eq!(MENU_COUNT, 28);
        assert_eq!(
            (menu(0).map(|p| p.name), menu(18).map(|p| p.name), menu(27).map(|p| p.name)),
            (Some("Bioluminescence"), Some("Struck Rooms"), Some("Footsteps"))
        );
        assert!(menu(28).is_none());
    }
}
