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
//! `docs/USER_GUIDE.md` describes how to play them and
//! `docs/verification/listening-manifest.md` records what was measured.
//! **Nobody has listened to them yet**: the names are directions, not
//! promises (TDD §9, MOR-15).

use crate::params::{Mode, ParamId, ParamValues, DESCRIPTORS, PARAM_COUNT};
use crate::state::Preset;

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
}

/// The factory or diagnostic patch called `name` (exact match).
pub fn find(name: &str) -> Option<&'static FactoryPreset> {
    FACTORY.iter().chain(DIAGNOSTIC.iter()).find(|p| p.name == name)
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
        description: "Scan. A wide-diffusion field read on a small circle through the depletion of U: few, low harmonics that drift as the spots grow. Slow attack; play chords in the middle of the keyboard. A4 and D4 sit on the path: striking them changes the waveform.",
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
        ],
    },
    FactoryPreset {
        name: "Living Reed",
        description: "Scan. A figure eight through slowly settling stripes: a steady, nasal tone with a quick attack and a little of the pitch anchor. A lead for the lower half of the keyboard; the tone creeps for the first quarter of a minute, then holds until notes disturb it.",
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
        ],
    },
    FactoryPreset {
        name: "Labyrinth Choir",
        description: "Scan, field only (no anchor). The three-lobed path crosses a labyrinth of wide stripes, left and right far apart: a dense, bright, slowly shifting sustained sound whose left and right differ. Slow attack and release; hold notes. Its pitch is carried by upper harmonics.",
        changes: &[
            (P::Mode, SCAN),
            (P::Feed, 0.042),
            (P::Kill, 0.059),
            (P::DiffusionU, 0.24),
            (P::FieldBlend, 0.35),
            (P::ScanPath, TREFOIL),
            (P::ScanRadius, 0.30),
            (P::Width, 0.8),
            (P::Anchor, 0.0),
            (P::Attack, 600.0),
            (P::Release, 2500.0),
            (P::OutputDb, 3.0),
        ],
    },
    FactoryPreset {
        name: "Blooming Glass",
        description: "Scan. A field of sparse, sharp spots read on a large circle through the product V: a waveform of narrow spikes, struck and decaying to a quiet sustain. Notes inject strongly here and a spot can stay where a key put it: the instrument remembers what was played.",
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
        ],
    },
    FactoryPreset {
        name: "Pulsing Coral",
        description: "Scan. A field that never settles (low Feed and Kill), read on a very small circle: a round bass whose tone keeps turning over by itself, with a quarter of the pitch anchor to hold the note. Play below middle C.",
        changes: &[
            (P::Mode, SCAN),
            (P::Feed, 0.018),
            (P::Kill, 0.047),
            (P::Evolution, 240.0),
            (P::FieldBlend, 0.5),
            (P::ScanRadius, 0.1),
            (P::Width, 0.15),
            (P::Anchor, 0.25),
            (P::Attack, 8.0),
            (P::OutputDb, 3.0),
        ],
    },
    FactoryPreset {
        name: "Rupture",
        description: "Scan, field only. The fastest chemistry in its most restless region, the three-lobed path at nearly full size, full width: a harsh, unstable drone that does not repeat. Long attack and release; hold one or two low notes and let it run.",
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
        ],
    },
    // ---- Spectrum: the field's spatial spectrum is the harmonic spectrum ----
    FactoryPreset {
        name: "Harmonic Garden",
        description: "Spectrum. The default field's spatial spectrum as an organ stop, tilted towards the low harmonics, with some pitch anchor. The registration changes for the first ten seconds as the pattern forms, and again whenever notes disturb it.",
        changes: &[(P::Mode, SPECTRUM), (P::SpectralTilt, 0.6), (P::Anchor, 0.15), (P::Attack, 60.0), (P::OutputDb, 4.0)],
    },
    FactoryPreset {
        name: "Ionic Cathedral",
        description: "Spectrum. Isolated spots have a broad spatial spectrum: many upper partials at similar strength, untilted, wide (left hears horizontal structure, right vertical). Slow attack, very long release. Quiet by nature: the field has little contrast.",
        changes: &[
            (P::Mode, SPECTRUM),
            (P::Feed, 0.034),
            (P::Kill, 0.063),
            (P::SpectralTilt, 0.0),
            (P::Width, 0.8),
            (P::Anchor, 0.1),
            (P::Attack, 500.0),
            (P::Release, 4000.0),
            (P::OutputDb, 4.0),
        ],
    },
    FactoryPreset {
        name: "Cellular Mist",
        description: "Spectrum. Small, still spots and a strong tilt: a soft, hollow pad with almost no movement of its own. The quietest preset; it is at full Output. Notes are what change it.",
        changes: &[
            (P::Mode, SPECTRUM),
            (P::Feed, 0.042),
            (P::Kill, 0.063),
            (P::SpectralTilt, 0.8),
            (P::Width, 0.6),
            (P::Anchor, 0.05),
            (P::Attack, 900.0),
            (P::Release, 3000.0),
            (P::OutputDb, 6.0),
        ],
    },
    FactoryPreset {
        name: "Prismatic Colony",
        description: "Spectrum, field only. A restless field at full width: the harmonics on the left and on the right rise and fall independently as structures turn. A shimmer for held chords in the upper half of the keyboard.",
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
        ],
    },
    FactoryPreset {
        name: "Chemical Organ",
        description: "Spectrum. Firm stripes at a very slow rate: a stable set of partials for playing keys, with a fast attack, a short release and a fifth of pitch anchor. The same every time until notes have worn the field.",
        changes: &[
            (P::Mode, SPECTRUM),
            (P::Feed, 0.050),
            (P::Kill, 0.059),
            (P::Evolution, 30.0),
            (P::SpectralTilt, 0.5),
            (P::Anchor, 0.2),
            (P::Attack, 6.0),
            (P::Release, 250.0),
            (P::OutputDb, 4.0),
        ],
    },
    FactoryPreset {
        name: "Crystal Lattice",
        description: "Spectrum. Narrow diffusion makes small structures, which puts the power into high shells: a dense band of upper harmonics, untilted. Bright; play in the lower half of the keyboard.",
        changes: &[
            (P::Mode, SPECTRUM),
            (P::Feed, 0.026),
            (P::Kill, 0.053),
            (P::DiffusionU, 0.08),
            (P::SpectralTilt, 0.0),
            (P::Anchor, 0.1),
            (P::Attack, 30.0),
            (P::OutputDb, 1.0),
        ],
    },
    // ---- Colony: sixteen regions ring sixteen resonators ----
    FactoryPreset {
        name: "Spore Bells",
        description: "Colony. The fastest chemistry in a region where product fills the whole field within two seconds: all sixteen resonators are then struck alike, a bright bell. The very first strike on a new field is faint (there is little product yet); notes dent the field and re-strike the bell a little.",
        changes: &[
            (P::Mode, COLONY),
            (P::Feed, 0.050),
            (P::Kill, 0.051),
            (P::Evolution, 480.0),
            (P::ColonyDecay, 1.5),
            (P::ColonyInharm, 0.35),
            (P::ColonyExcite, 0.5),
            (P::Anchor, 0.05),
            (P::Attack, 2.0),
            (P::Sustain, 1.0),
            (P::Release, 1500.0),
            (P::OutputDb, 6.0),
        ],
    },
    FactoryPreset {
        name: "Metallic Habitat",
        description: "Colony, field only. Full inharmonicity over a field of stripes, half a second of ring: a clangorous pluck whose partials are detuned by how full each region is. Give the field a second after loading.",
        changes: &[
            (P::Mode, COLONY),
            (P::Feed, 0.054),
            (P::Kill, 0.057),
            (P::Evolution, 480.0),
            (P::ColonyDecay, 0.5),
            (P::ColonyInharm, 1.0),
            (P::ColonyExcite, 0.3),
            (P::Anchor, 0.0),
            (P::Attack, 2.0),
            (P::Sustain, 1.0),
            (P::Release, 500.0),
            (P::OutputDb, 6.0),
        ],
    },
    FactoryPreset {
        name: "Insectoid Cavern",
        description: "Colony, field only. A field that never settles, full excitation, full width: after the strike the resonators are struck again whenever their regions change, irregularly, from different sides. Hold a note and listen to it being played by the chemistry.",
        changes: &[
            (P::Mode, COLONY),
            (P::Feed, 0.018),
            (P::Kill, 0.047),
            (P::Evolution, 480.0),
            (P::ColonyDecay, 0.8),
            (P::ColonyInharm, 0.6),
            (P::ColonyExcite, 1.0),
            (P::Width, 1.0),
            (P::Anchor, 0.0),
            (P::Attack, 5.0),
            (P::Sustain, 1.0),
            (P::OutputDb, 6.0),
        ],
    },
    FactoryPreset {
        name: "Glass Germination",
        description: "Colony. A pattern that grows and then dissolves into an even field over the first quarter of a minute: early strikes have uneven partials, later ones ring evenly. Nearly harmonic, three seconds of ring, a tenth of pitch anchor.",
        changes: &[
            (P::Mode, COLONY),
            (P::Feed, 0.038),
            (P::Kill, 0.055),
            (P::Evolution, 300.0),
            (P::ColonyDecay, 3.0),
            (P::ColonyInharm, 0.15),
            (P::ColonyExcite, 0.2),
            (P::Width, 0.6),
            (P::Anchor, 0.1),
            (P::Attack, 2.0),
            (P::Sustain, 1.0),
            (P::Release, 3000.0),
            (P::OutputDb, 6.0),
        ],
    },
    FactoryPreset {
        name: "Crumbling Shell",
        description: "Colony, field only. A tenth of a second of ring, strong inharmonicity, and the largest injection: every hit converts a disc of the field, which re-strikes the region it fell in. Percussion; different keys hit different places. Give the field a second after loading.",
        changes: &[
            (P::Mode, COLONY),
            (P::Feed, 0.058),
            (P::Kill, 0.053),
            (P::Evolution, 480.0),
            (P::Injection, 1.0),
            (P::InjectRadius, 6.0),
            (P::ColonyDecay, 0.1),
            (P::ColonyInharm, 0.8),
            (P::ColonyExcite, 1.0),
            (P::Anchor, 0.0),
            (P::Attack, 2.0),
            (P::Sustain, 1.0),
            (P::Release, 150.0),
            (P::OutputDb, 6.0),
        ],
    },
    FactoryPreset {
        name: "Symbiotic Pulse",
        description: "Colony. The restless field at full rate, the longest ring and full excitation: a modal drone that the changing regions keep feeding, over a tenth of pitch anchor. Slow attack; hold low notes for a long time.",
        changes: &[
            (P::Mode, COLONY),
            (P::Feed, 0.018),
            (P::Kill, 0.047),
            (P::Evolution, 480.0),
            (P::ColonyDecay, 4.0),
            (P::ColonyInharm, 0.25),
            (P::ColonyExcite, 1.0),
            (P::Width, 0.8),
            (P::Anchor, 0.1),
            (P::Attack, 400.0),
            (P::Sustain, 1.0),
            (P::Release, 3000.0),
            (P::OutputDb, 6.0),
        ],
    },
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
        for p in FACTORY.iter().chain(DIAGNOSTIC.iter()) {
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
    }
}
