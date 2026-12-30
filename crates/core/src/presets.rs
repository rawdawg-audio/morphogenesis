//! The factory patches: fixed parameter data, no randomness, nothing that
//! needs another plugin.
//!
//! Each patch lists only what differs from the schema defaults.
//! `docs/USER_GUIDE.md` describes how to play them; `cargo xtask listen`
//! renders each one, and `docs/verification/listening-manifest.md` records
//! what was measured.

use crate::params::{ParamId, ParamValues, DESCRIPTORS, PARAM_COUNT};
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
    pub fn mode(&self) -> crate::params::Mode {
        self.values().mode()
    }
}

/// The factory patch called `name` (exact match).
pub fn find(name: &str) -> Option<&'static FactoryPreset> {
    FACTORY.iter().find(|p| p.name == name)
}

use ParamId as P;

/// The factory patches, in menu order. PROVISIONAL until the solver survey
/// and the listening renders have been read (slice 7): only the default is
/// here so far.
pub static FACTORY: [FactoryPreset; FACTORY_COUNT] = [FactoryPreset {
    name: "Bioluminescence",
    description: "Scan, the default field. A warm pad whose waveform is a circle through the growing spots.",
    changes: &[(P::Attack, 120.0), (P::Release, 1800.0)],
}];

/// Number of factory patches.
pub const FACTORY_COUNT: usize = 1;
