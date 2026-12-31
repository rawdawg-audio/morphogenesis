//! Morphogenesis core: the reaction-diffusion field, its three readouts and
//! everything that is independent of a plugin format or a window system.
//!
//! * [`params`]: the one parameter schema (IDs, keys, ranges, mappings, text).
//! * [`field`]: the shared 64×64 Gray–Scott field: the positivity-preserving
//!   split solver, the seeded initial state, note injection and the
//!   sample-counted 60 Hz clock.
//! * [`readout`]: Scan, Spectrum and Colony, the band-limited table
//!   oscillator they feed, and the picture of the field for the editor.
//! * [`trig`]: the pure-arithmetic sine and cosine of the audio path.
//! * [`envelope`], [`voice`], [`midi`]: ADSR, voices, note ownership, events.
//! * [`engine`]: the instrument. Sample-accurate, allocation-free processing.
//! * [`state`], [`presets`]: the versioned document format and factory patches.
//! * [`rt`]: lock-free transport between the audio thread and the rest.
//! * [`analysis`]: measurement and offline rendering helpers for tests and tools.
//!
//! No `unsafe`, no host SDK, no UI.
#![forbid(unsafe_code)]

pub mod analysis;
pub mod engine;
pub mod envelope;
pub mod field;
pub mod midi;
pub mod motion;
pub mod params;
pub mod presets;
pub mod readout;
pub mod rt;
pub mod state;
pub mod trig;
pub mod voice;
pub mod world;

/// Product name shown to hosts and users.
pub const PRODUCT_NAME: &str = "Morphogenesis";
/// Stable CLAP plugin ID (ADR 0001). Never change after a release.
pub const CLAP_ID: &str = "com.leo-aa88.morphogenesis";
/// Vendor string (ADR 0001).
pub const VENDOR: &str = "leo-aa88";
/// Project URL.
pub const URL: &str = "https://github.com/rawdawg-audio/morphogenesis";
/// One-line description shown by hosts.
pub const DESCRIPTION: &str = "Reaction-diffusion synthesizer";
/// Plugin version (the workspace version).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Latency reported to hosts, in frames: none.
pub const LATENCY_FRAMES: u32 = 0;
