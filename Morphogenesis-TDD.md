# MORPHOGENESIS — Technical Design Document & Acceptance Contract

**Design:** 1.0 · **Target:** 0.1.0 · **Date:** 2026-12-29  
**Product:** Morphogenesis — reaction-diffusion synthesizer  
**Proposed repository:** `rawdawg-audio/morphogenesis`  
**Platforms:** Windows x64 (MSVC), Ubuntu x86_64 (22.04+) · **Formats:** CLAP, VST3  
**Proposed license:** AGPL-3.0-or-later

The plugin grows an evolving two-dimensional chemical field and reads it as sound. This document is the proposed implementation/review contract, with requirements MOR-01…MOR-15. Numbers and musical results are engineering proposals until measured; illustrative module names and Rust signatures can be adapted without weakening requirements. No implicit repository creation, push, tag, release, machine installation or modification of sibling projects is authorized.

## 1. Product thesis

Mandelbrot grows a recursive spectrum; Attractor integrates continuous nonlinear trajectories; Morphogenesis evolves an entire spatial field. The differentiator is not a decorative chemical animation controlling a generic noise generator. A deterministic Gray–Scott reaction-diffusion simulation supplies the waveform, harmonic distribution or excitation of the actual instrument. Playing notes perturbs the chemical field. Subsequent notes inherit the altered environment, so repeated performances with the same seed and event timeline are repeatable, yet notes can change timbre over time.

### Musical targets

- Growing pads, breathing organs, soft evolving flutes and glassy leads.
- Organic, harmonically rich basses, mutating metallic textures and crystalline timbres.
- Colony-driven bells and alien percussion, changing as chemical regions become active or decay.
- Long evolving drones with real variation rather than arbitrary randomized modulation.

Patterns alone do not have an acoustic identity; these sounds are hypotheses about the specific readout mappings. Demonstrate with actual dry engine renders and listening, not visual beauty. Event Horizon and Mutation can follow Morphogenesis in an ordinary host chain; Stargate may visualize its audio. No sibling is needed for it to run.

### v0.1 scope

One 64×64 periodic shared chemical field per instance, CPU-only deterministic solver and fixed 60 Hz control/readout clock; 8 polyphonic voices. All voices influence and observe the shared field. Three distinct ways of playing it:
1. **Scan** — periodically read a closed spatial trajectory, producing a band-limited evolving wavetable at MIDI-key pitch. Primary engine, validate first.
2. **Spectrum** — reduce the actual field's 2D spatial Fourier power into radial harmonic amplitudes. Real evolving spectra, not an arbitrary preset harmonic bank.
3. **Colony** — sixteen fixed chemical regions drive damped resonant modes with occupancy and activity-dependent excitation. A coarse-grained sonification, not a claim of tracking biological organisms or exact connected components.

All three share the same field, note handling, state and editor. Optional explicit sine anchor controls pitch salience and preserves some sound during field extinction; Anchor=0 is pure field-derived synthesis. Allow actual silence in degenerate settings. Instrument, not an audio effect: stereo output, note events, no audio input.

Out of scope: multiple chemical species/models, arbitrary PDE scripting, infinite/variable grids, per-voice PDEs, connected-component tracking, GPU computation, worker-thread solver dependencies, self-generation without notes, tempo sync, sequencer, MIDI output, external assets, effects/filter/reverb, microtonal/MPE, AU/AAX/VST2/LV2, macOS and standalone DAW. Fixed grid and clock prevent graph/latency churn. Do not add excluded features behind flags.

## 2. Repository and reference conventions

Follow the actual [Attractor](https://github.com/rawdawg-audio/attractor) and [Mandelbrot](https://github.com/rawdawg-audio/mandelbrot) instrument architecture: one core, shared editor, thin CLAP/VST3 adapters, xtask, independent oracles, ADRs, progress/gate evidence and CI/release automation. Attractor's AGENTS.md, Cargo.toml and PROGRESS.md were inspected for this design. Review its Windows clipped-window paint flood, X11 close/host-thread gesture fix, bounded test message pump and UTF-8 script regression before adapting editor/test tooling. [Event Horizon](https://github.com/rawdawg-audio/event-horizon) supplies an FFT and effect/routing reference; [Mutation](https://github.com/rawdawg-audio/mutation) if available is an additional FFT example, not a dependency. [rawDAWg](https://github.com/rawdawg-audio/rawDAWg) is a **read-only reference host**, never coupled to this plugin.

At implementation start read actual sibling source and record revision SHAs and provenance of all adapted same-owner, compatible-license infrastructure. No rawDAWg code or ID copying, no modifications to siblings, no host-specific fixes in the plugin. Host defects receive minimal standards-compliant reproductions and findings. Baseline native Rust toolchain 1.99.0 / edition 2021, clack-plugin/clack-extensions 0.2.0, vst3 0.3.0, egui 0.37.0, egui-baseview 0.9.0, baseview 0.4.2, realfft 3.5.1 or compatible pinned rustfft complex FFT for 2D transforms. Verify real installed versions/APIs and licenses; don't guess or invent. Pin exact crate and action versions, commit Cargo.lock, crates.io only. Core safe Rust, no generic plugin framework or external synth/DSP engine. FFT primitives allowed; solver and musical mappings implemented here.

```
morphogenesis/
  Morphogenesis-TDD.md
  AGENTS.md
  CLAUDE.md                  # delegates to AGENTS.md
  PROGRESS.md
  README.md
  CHANGELOG.md
  CONTRIBUTING.md
  SECURITY.md
  CODE_OF_CONDUCT.md
  LICENSE
  THIRD-PARTY-NOTICES.md
  Cargo.toml
  Cargo.lock
  rust-toolchain.toml
  deny.toml
  about.hbs
  .cargo/config.toml         # cargo xtask alias
  .github/workflows/{ci,release}.yml
  .github/dependabot.yml
  crates/
    core/
      Cargo.toml
      src/{lib,params,engine,voice,midi,envelope,rt,state,presets,analysis}.rs
      src/field/{mod,solver,seed,injection,clock}.rs
      src/readout/{mod,scan,spectrum,wavetable,colony,telemetry}.rs
      tests/{mor01_*,mor02_*,mor03_*,mor04_*,mor05_*,mor06_*,mor07_*}
      tests/common/mod.rs
    editor/
      Cargo.toml
      src/{lib,ui,port,window,library,field_view}.rs
      tests/mor08_editor.rs
    clap/
      Cargo.toml
      src/...
      tests/{mor09_clap_abi,mor09_clap_gui}.rs
    vst3/
      Cargo.toml
      src/...
      tests/{mor10_vst3_abi,mor10_vst3_gui}.rs
  xtask/
    Cargo.toml
    src/...
  test-support/{alloc_guard,host_window}.rs
  scripts/
    check_pins.py
    check_test_inventory.py
    mutation_check.py
    test_release_scripts.py
    release/...
    rawdawg_journey.py
    rawdawg_drive.py
  docs/
    IMPLEMENTATION_PLAN.md
    USER_GUIDE.md
    adr/{0001-scope-identities-license,0002-invariants-failure-model,
         0003-reaction-diffusion,0004-sonification-and-budget,
         0005-state-event-and-thread-contract}.md
    verification/{README,acceptance,hosts-and-validators,rawdawg,
                  rawdawg-host-findings,bench,mutation,listening-manifest}.md
    verification/{logs,screenshots}/
```

Granularity illustrative; keep implementation simple. Core `#![forbid(unsafe_code)]`, no host/GUI/I/O dependencies; editor depends on core, adapters depend on core/editor, not each other. One parameter schema, engine, voice ownership and state. Audited necessary unsafe in FFI/embedding only; SAFETY comments and denied undocumented unsafe/unsafe operations in unsafe functions.

Stable identity proposal: display name Morphogenesis, vendor `leo-aa88`, CLAP ID `com.leo-aa88.morphogenesis`, two unique VST3 class IDs processor/controller (generate and record once, verify no sibling collision), state `morphogenesis-state` v1, preset `morphogenesis-preset` v1, extension `.morphogenesispreset`, packages `morphogenesis-<version>-<linux|windows>-x86_64`, `Morphogenesis.clap` and `Morphogenesis.vst3`. Confirm legal publisher/license/signing before release. IDs/keys immutable across versions, never reuse.

## 3. Shared reaction-diffusion system (MOR-01)

### 3.1 Equations and domain

Gray–Scott PDE in dimensionless mathematical time t, spatial cell spacing h=1:

```
du/dt = Du ∇²u − u*v² + F*(1−u)
dv/dt = Dv ∇²v + u*v² − (F+k)*v
```

u is replenished reactant, v reaction product, Du/Dv diffusion, F feed, k kill. See John E. Pearson, [Complex Patterns in a Simple System](https://arxiv.org/abs/patt-sol/9304003), 1993; [MIT CSAIL Gray Scott model](https://groups.csail.mit.edu/mac/projects/amorphous/GrayScott/); [Information geometric analysis of phase transitions in complex patterns: the case of the Gray–Scott reaction–diffusion model](https://iopscience.iop.org/article/10.1088/1742-5468/2016/04/043301), including example Du=.16 Dv=.08. Scanned synthesis principle: [Csound documentation](https://csound.com/docs/manual/SiggenScanTop.html) (slow evolving state sampled around a closed path); the chemical solver/readout are this project's own design.

Grid N=64 each axis, toroidal periodic boundaries, row-major indexing y*N+x; use precomputed neighbor indexes or wrap via power-of-two masking, test x/y orientation and both wrap edges. N fixed, 4096 cells per species. One field per plugin instance. Float64 initially; if optimization uses Float32, prove stated tolerances and safety with evidence. Parameter domain F=[.01,.08], k=[.045,.075], Du=[.08,.24], diffusion ratio R=[.25,.75], Dv=Du*R; default .035,.060,.16,.5. Different settings can lead to spatially uniform equilibria, static spots, moving patterns, irregular structures or extinction. No fake regeneration unless user reseeds/injects, no “percent chaos” or named guaranteed bifurcations. Do not claim accurate real chemistry in seconds; this is a numerical model used musically.

### 3.2 Positivity-preserving first-order split integrator

Fixed dt=.5 model-time units. A bounded first-order Lie splitting avoids unstable per-cell explicit reaction updates and expensive exponentials inside every cell. For each substep with fixed current F,k,Du,Dv:

1. Simultaneous five-point diffusion using old arrays into scratch:

```
U = (1−4*Du*dt)*u[x,y] + Du*dt*(uL+uR+uT+uB)
V = (1−4*Dv*dt)*v[x,y] + Dv*dt*(vL+vR+vT+vB)
```

2. Frozen-V implicit donor transfer (a first-order approximation to the reaction, not exact coupled solution):

```
q = dt * V*V
d = U * q/(1+q)
U_r = U − d
V_r = V + d
```

3. Exact linear feed/removal subflow, constants calculated once per substep:

```
u_next = (1−a) + a*U_r       # a = exp(−F*dt)
v_next = b*V_r               # b = exp(−(F+k)*dt)
```

Use nonnegative algebraically stable expressions e.g. U_r=U/(1+q) if cancellation would hurt. No in-place Gauss–Seidel update or unrecorded stencil/step adaptation. Double-buffer full fields; commit candidate only after finite/nonnegative invariant check. Do not clamp valid concentration to [0,1] artificially or boost contrast in solver. u stays ≤1 in exact arithmetic, v need not be ≤1. Allow explicit small FP tolerance during validation; count roundoff correction separately if needed, do not conceal actual faults. Preserve positivity through actual algebra, not periodic clipping.

**Numerical bound:** diffusion Courant coefficients αu=Du*dt≤.12, αv≤.09, so weights nonnegative and sum 1. Periodic diffusion preserves summed mass of each species. Transfer d is nonnegative and ≤U, preserves total mass, cannot create negative concentrations; U remains ≤1. Feed/removal satisfies for S=∑(u+v):
S_next ≤ N²(1−a)+a*S since b≤a; if S≤N² initially then S≤N². Note injection below transfers locally u→v, so also preserves S. Thus v≥0 and ≤N² globally in exact arithmetic; reasonable admitted fields are much smaller, but no upper bound v≤1 is asserted. Verify mass, finite values, conservation in isolated stages, positivity, constant equilibria and no state drift from wrap bugs. Bound candidate mass to N²*(1+1e−7) for f64 and individual concentration to finite admitted envelope (u≤1+1e−9, v≤N²*(1+1e−7)); adjust tolerance only with measured error analysis. If validation fails, retain last committed good field, clear pending injection, latch fault and pause evolution until deliberate reseed/state load/reset. Do not fabricate a new field or silently clip. Keep last good readout finite; an already sounding voice can continue as frozen field. Publish solver-fault counter and state. Readout fault clears/retains last good table rather than emits invalid audio, logged by counter, never fault-normalized to full scale.

The split is first-order in dt on fixed grid; demonstrate step-halving convergence over short finite horizons against independent finer-step reference (use same discrete Laplacian independently implemented with direct RK4 or smaller positivity-preserving step). Verify at representative legal params and nondegenerate seeds, target joint normalized L2 error ≤0.10 and separate V error ≤0.20 (denominator max(1, ||reference||₂) for each) at T=5 model-time units vs finer reference with dt≤.03125; report U and V errors separately so a near-uniform U cannot hide V errors, and establish observed convergence order. These are prototype targets; record valid cases that need amendment rather than hide them. Long-horizon pointwise agreement not expected near pattern transitions; report statistical activity/variance/mass, snapshots, not formal chaos proofs. Test actual dt and grid, smaller hand fixtures, no test-only fast solver.

### 3.3 Deterministic initial perturbations

Initialize u=1,v=0, then create six circular perturbation patches on 3×2 regularly spaced centers (x=(col+.5)*N/3, y=(row+.5)*N/2), jitter x,y independently by [-3,+3] cells using stable indexed integer hash from Seed (SplitMix64 with documented constants, high 53-bit normalization). Radius per patch 4…6 cells deterministically selected from hash. Periodic shortest displacement. For each patch w=.5*(1+cos(pi*d/radius)) if d<radius else 0; combine patches by max. Set u=1−.5w,v=.5w. Total initial mass N², finite, smooth, nontrivial immediate readout. No RNG based on system time/OS or GUI. Seed 0…65535 default 2026. Same initial patch/reset and Seed yield exact same field on same target/build. No warm-up thousands of iterations on audio note-on/reset. At prepare/reset/reseed build initial field directly in bounded work (6*N² or equivalent) and actual initial readouts. Validate seed perturbation and coverage; does not claim all trajectories become interesting. Different seed may change field and spectrum.

### 3.4 Fixed simulation clock and bounded work

Clock advances ONLY on processed audio samples. Admit integer-Hz host sample rates 32,000…192,000 (explicit major rates 32/44.1/48/88.2/96/176.4/192 kHz); reject unsupported fractional/nonfinite/out-of-range rates, document. Integer accumulator starts at 0, each host sample after events adds 60, tick if accumulator≥sample_rate, subtract sample_rate. At most one tick/sample. Tick intervals vary by at most one sample at nondivisible rates; no dependence on host block size. Evolution Rate in [0,480] model-time units per audio second, default 180. Each 60Hz tick adds Rate/(60*dt) to fractional step credit, runs floor(credit) substeps (max 16), carries fractional remainder; bound rounding at cap, no unlimited backlog. Rate changes sample-smoothed (§7) and evaluated at tick. Actual model time equals sum executed steps*dt; meter it, step count, clock and effective Rate. Rate=0 pauses PDE but retains injections/readout; Freeze stops PDE AND ignores note injection, no backlog/catch-up; discard pending injection on entering Freeze, retain fractional substep credit. Readout geometry changes still affect field sampling in Freeze. Display meanings clearly. Unfreeze resumes clock normally. Reset/reseed zeroes fractional credit.

Field can keep evolving with no sounding notes when host calls process; CLAP requests continue when evolving (not false audio tail), VST3 can be suspended by host, no promise idle wall-clock evolution when processing calls stop. No background clock, workers doing catch-up, or device timers. Silence requires no active voices/tails regardless of field activity.

## 4. Playing the field (MOR-02)

### 4.1 Injection event

Each admitted MIDI/native NoteOn with positive velocity excites field once. Match NoteOn lifecycle before injection; a valid stolen-voice replacement still injects. Velocity normalized 0…1 (MIDI zero-velocity note-on is a release). For key m=0…127:
```
cx = N*((m mod 12)+.5)/12
cy = N*(floor(m/12)+.5)/11
alpha(x,y) = InjectionAmount * velocity * .5*(1+cos(pi*d/Radius))
             for periodic Euclidean d<Radius; 0 otherwise
```
Radius integer 2…6 cells, Amount [0,1]. Build bounded pending fractional transfer per affected grid cell using p←1−(1−p)*(1−alpha), so multiple notes combine without unbounded queue or concentration explosion. Compute only compact bounded neighborhood (≤15×15 candidates) with periodic wrap and no duplicate cells. At next tick after event, apply one mass-conserving transfer d=p*u, u←u−d,v←v+d, clear p. Injection occurs before PDE steps/readout. Readout and active voice states reflect that disturbance through bounded interpolation. Note-ons at same sample handled in defined event order; commutative composition up to FP. Disturbance position depends on key not performance serial; same key reinjects a region whose prior state may differ. Note-off affects voice envelope only. Do not mutate from invalid/rejected events or if Freeze true; Seed/state load discards older pending injections. Field injection intentionally persists after note release/voice steal. Document field interaction is global even though audio notes polyphonic. Meter actual injection position/amount/time and show overlay.

### 4.2 Field-to-signal quantity

A bounded scalar readout shared by Scan and Spectrum:
```
q(x,y) = 2*((1−B)*(1−u) + B*v/(v+.25)) − 1
```
B=Field Blend [0,1], default .65. Saturating readout only, never modifies solver. Remove spatial/scan means before generating periodic signal so uniform field has zero field-derived audio. Do not dynamically normalize quiet fields to full amplitude or inject random harmonics to fake life. Optional sine Anchor a∈[0,1], output (1−a)*field_audio+a*sin(2πφ) with continuous note phase. Anchor default .20, useful for pitch and when field goes flat. Anchor=0 means absolutely no generic carrier; field may be silent. Anchor=1 pure pitched reference. At Width=0 stereo bit-equal for same notes. Expose concentration variance/contrast, mark very low contrast neutrally (not “fault”).

## 5. Three sound engines, one field (MOR-03, MOR-04)

All three global readouts computed from the same post-tick field; prepare initial readout at reset so no needless start latency. Mode selector applies on next note (latched per voice, visible); already sounding notes retain their mode but evolve with shared field. Calculate all three readouts every tick, then optimize only if strictly equivalent under mode switching and history. No independent PDE per voice, no 2D FFT per audio sample, no opaque GUI solver. Field/readout updates 60Hz; audio oscillators continuously render at host sample rate. New target tables/region coefficients ramp linearly from previous target over the next exact tick interval (derived from accumulator and fs); field sampling incurs a one-tick freshness ramp, not constant host audio delay. First tick builds on prepared state. During reseed/load, crossfade readouts the same way, retain active voice phase and envelope. No per-tick phase reset, no discontinuous table swap.

### 5.1 Scan — evolving periodic waveform

For 256 points m=0…255 and t=2πm/256, sample q bilinearly on torus along closed path p(t) (coordinates normalized 0…1, wrapped):
- Circle: (cx+r*cos(t), cy+r*sin(t))
- Figure Eight: (cx+r*sin(t), cy+r*sin(2t))
- Trefoil Trace: (cx+r*cos(2t), cy+r*sin(3t)); descriptive closed Lissajous path, not a mathematical knot in 2D.

Scan Center X/Y [0,1] (endpoints equivalent spatially) default .5 each, Radius [.08,.45] grid proportion default .32. Stereo L/R centers cx∓.10*Width, cy unchanged; Width=0 use precisely same table. Geometry changes smoothed over 40ms and captured at tick; discrete path changes switch target path then crossfade tables (including repeated changes). Show actual closed spatial trace on field. Samples at τ=0…2π exclusive; avoid duplicated endpoint. Bilinear sampling wrap correct across seams. Mean removal before DFT. Map normalized 1D FFT coefficients C_n = DFT(samples)/256; DC=0; discard n>64, maintain conjugate symmetry. No arbitrary extra harmonics or gain normalization that amplifies quiet fields. Scale by 1/max(1,2*sum_{n=1..64}|C_n|) to bound truncated inverse amplitude; no boost (norm≥1). See common bandlimited tables below.

Each note scans with continuous f=440*2^((m−69+bend)/12); phase φ∈[0,1) advances f/fs at every sample, even masked harmonics. Scan path radius/shape controls timbre, not fundamental repetition frequency. Some waveforms have little/zero first harmonic; pitch perception may be octave-ambiguous. Explicit Anchor restores a visible sine reference; never claim exact detected f0 for all field-only patches.

### 5.2 Spectrum — 2D Fourier harmonic synthesis

Remove mean of full q field; compute actual 64×64 2D complex DFT (separable row then column FFT, prepared scratch and plans); normalize by N². Signed kx,ky∈[-32,31] or equivalent Nyquist indexing. For each non-DC coefficient with radius r=sqrt(kx²+ky²), shell n=round(r), 1…45. Accumulate P_n=sum |C(kx,ky)|². Full complex coefficients (not half-spectrum double-count mistakes), verify Parseval ∑P = spatial mean squared of centered q. Precompute shell indices and directional weights. Width creates modest directional stereo readout from same field: wL=(1−W)+W*kx²/(kx²+ky²), wR=(1−W)+W*ky²/(kx²+ky²). Accumulate weighted powers P^L/P^R, take sqrt; W=0 use equal values. Not an invented spatial reverberation.

Harmonic amplitude A_n=sqrt(P_n)*n^(−SpectralTilt), Tilt [0,1.5], default .25. Normalize by max(1,sum A_n) without boosting. Fixed phase per shell from independent hash of Seed and n (same phase in both channels); preserve carrier φ and table interpolation across field evolution and Seed changes. Construct complex periodic coefficients C_n=(A_n/2)*exp(i*θ_n) and conjugate, zero DC. No separate invented signal in pure Spectrum mode: amplitudes depend only on measured field power. Radial mapping ignores arrangement/translation of equal-power patterns, unlike Scan; mark this limitation. All shell mapping actual, not arbitrarily mapping individual pixels to MIDI notes. Color-coded output spectral plot shows actual amplitudes and frequency mask. Tests spatial plane wave → expected shell, mean invariant, rotations with expected anisotropic stereo, no DC, radial energy bounds, shell changes and sound. Use common wavetable builder.

### 5.3 Shared bandlimited table oscillator (Scan and Spectrum)

Build M=256 periodic time-domain tables from coefficients using prepared inverse FFT: harmonic cutoffs 1,2,4,8,16,32,64; zero all coefficients above cutoff, store periodic endpoint by wrap, no real Nyquist bin contribution. Use 1/M or inverse scaling consistently with analysis normalized coefficients (unit sine test). For each cutoff and channel maintain previous/target tables, fixed buffers; interpolation between tables preserves finite amplitude. At audio render choose safe harmonic count s=.48*fs/f. For s≥2, select largest available cutoff H≤s, blend lower cutoff H/2 to H using clamp(log2(s/H),0,1); if s≥128 use full H=64; if 1≤s<2 use cutoff1; if s<1 fade/silence via fundamental mask. At crossing s=2, lower=1 and blend0 so continuity; highest interpolation likewise reaches full. For varying bend choose continuous weights, not abrupt mip switches. Use periodic linear interpolation in table phase (or measured cubic only if proven bounded; prefer linear). Apply fundamental taper 1 for f/fs≤.40 then raised cosine to zero at .48. For high harmonics, H limited so no included static partial is at or above .48 fs except transition edge; conservative masks and temporal interpolation mitigate but do not claim ideal alias elimination (time-varying coefficients and table interpolation still create sidebands/images). Measure alias/artifacts against high-rate/direct additive references; document performance and quality. No oversampling latency necessary for this bandlimited design, no hidden low-quality mode. Exact pure sine Anchor uses same phase and mask; test pitch at low/high notes, pitch bend and rate independence. Readout path temporal interpolation shared by all voices, no per-voice FFT.

### 5.4 Colony — regional resonators

Coarse-grain one actual field into fixed 4×4 tiles of 16×16 cells, row-major tile index i=0…15. Tile activity a_i=mean(v/(v+.25)); delta d_i=|a_i,new−a_i,prev|. Also show highest activity tiles. This is a continuous regional proxy: no exact colony count, connected components, arbitrary topology or allocation. Field Blend affects Scan/Spectrum only; Colony measures V product. No noise/random source independent of field.

Each Colony voice has 16 complex resonator states z_i initialized at note-on to real a_i of the most recent completed readout (bounded [0,1]); frequency:
```
ratio_0 = 1
ratio_i = (i+1) * sqrt(1 + I*(i+1)^2/256)
          * (1 + .20*I*(2*a_i−1)), i>0
f_i = f * ratio_i
rho = exp(−1/(DecayTime*fs))
z_i[n+1] = rho * exp(i*2*pi*f_i/fs) * z_i[n]
```
I=Inharmonicity [0,1], DecayTime amplitude e-fold [.04,4]s. Tile activities and frequency ratio interpolate every tick, note f pitch-bent smoothly, rotate phase without resetting. For continuous activity, at each tick derive E_i=clamp(ColonyExcite*4*d_i,0,.2); re-excite toward real value a_i over the next 2ms (rounded up to ≥1 sample) using per-sample factor e_i=1−(1−E_i)^(1/L). During that interval update after free resonator evolution z←(1−e_i)*z+e_i*a_i; otherwise e_i=0. Note-on is one impulse; after steady field resonances decay, by design. Convex excitation and ρ<1 ensure |z|≤1 in exact math for admitted start, verify with FP tolerance. No signal from empty tile and no spontaneous excitation at constant field besides initial note; freeze suppresses evolution and activity excitation once last short interpolation drains. Recovery after new injections. A voice may sound mostly at attack when field is stable; anchor can sustain pitch. Resonator coefficients prepared/cached where possible, rotation via measured bounded lookup or sin/cos; maintain modulus accuracy and no numerical growth. Frequency guards: phase step modulo; actual output gain mask 1 through .40fs, raised-cosine taper to zero at .48fs per mode, no above-Nyquist folding into output. High masked modes can remain bounded state for phase continuity; test sweep and release.

Stereo equal-amplitude tile pan p=((tile_x+.5)/4*2−1)*Width, gains L=(1−p)/2, R=(1+p)/2. Output sum Re(z_i)*mask*gain /8; each channel magnitude≤1 (sum of four-column p=0), no normalization based on active modes. Width0 gives exactly same channels. Apply same Anchor blend and pitch reference. No sustained random “grain” loop, filter bank feedback into PDE or hidden FX. Defining these as damped complex resonators is a reduced modal model, not a claim to simulate acoustic geometry — distinguish from future Chimera.

## 6. Audio path, voices and MIDI (MOR-04, MOR-05, MOR-06)

8 voices, shared field/readout and per-voice phase, mode, ADSR, note identity, bend, velocity, Colony states if latched; fixed pool of 16 residual fade entries with own origin identity. ADSR: finite linear attack to 1, decay toward smoothed sustain (interpolate from 1 by elapsed fraction), sustain tracks value, release from current envelope to exact zero; latch durations at stage entry, round to nearest positive host sample. Stage changes apply on next entry, no phase reset. Velocity factor=(1−sensitivity)+sensitivity*v. Pitch bend ±2 semitones per channel, smoothed 5ms. Pure pitch reference A4=440. No MPE, note expressions not advertised. Support native CLAP note IDs and negotiated MIDI dialect, VST3 note IDs/legacy key fallback and MIDI mapping where supported. Correct sustained notes and channel isolation. Native CLAP wildcard off/choke matching by provided fields; MIDI repeats FIFO among MIDI press records only; note-on velocity zero off; CC64 sustain, CC123 releases and clears sustain on channel, CC120 cuts, full reset clears voices/ledger/controllers/residuals. Choke cuts matched voice and own residual, not global chemical field. CLAP NOTE_END as required by actual pinned header/spec; verify not from memory. No stuck notes.

Deterministic fixed voice allocation lowest free slot, then releasing voice lowest envelope, then oldest active, tie stable indices. Stolen voice's last finite stereo contribution fades 32 host samples in separate residual slot; if all 16 residual slots busy terminate oldest with correct lifecycle, explicitly accepted pathological click. Tombstones hold outstanding identity so old key-up cannot affect newer note; bounded 4096 outstanding ledger, on exhaustion fail closed clear voices/pending ledger/controllers/injections (last committed field remains), flag. Separate current releases and native output notification lifecycle; no unbounded retry or dropped release. Reuse carefully verified Attractor note/event infrastructure after reading actual code and licensing, rather than inventing anew.

Per-voice output multiplied by envelope, velocity and fixed nominal polyphony headroom 1/4. Master output gain default −6 dB, smooth linear amplitude. Sum active voices/residuals, protect final sample via symmetric ceiling linear through |x|=.85, above sign(x)*(.85+.14*(1−exp(−(|x|−.85)/.14))), final clamp ±.99/finite guard. Meter pre/post peak and protection/fault count; no live automatic loudness normalization. Exact silence no active voices/residuals even while field evolves. Waveform/modes band-limited as specified; optional extra DC blocker only if justified by measured artifact and ADR (DC removed from Scan/Spectrum; dynamic Colony impulses may produce asymmetry, measure). Do not add latency. Report zero samples latency; release tail maximum 20s plus 32 residual frames, conservative and honest. Native note activity keeps processing. Simulation time is independent from tempo and host GUI.

Event timeline: apply canonical events before rendering sample n. Field tick after event application and before rendering n (clock add as §3.4); tick injection derived from events at same sample. Mode/Seed changes exact target at event, Seed/field reset scheduled before next tick unless full reset; note-on uses latched mode and current readout. In case of seed/load and note at same frame, order: successful load committed at block start, Seed param update clears earlier pending injections immediately and schedules reset, subsequent NoteOns add to new field pending transfer; multiple Seed changes discard prior injections by order. At tick reset field to newest seed then apply surviving pending injections if not frozen, run PDE steps then build readouts. Load resets field even when seed unchanged, held voices retain mode/phase/envelope and crossfade to new readout. No note injection on mode/parameter changes. Full host reset immediately clears voices/controller/counters/seed-derived field, clock/step credit/pending injections, rebuilds readouts in bounded work; patch retained. Pure field recall reproducible from seed, not snapshot resume.

## 7. Parameter schema and transitions (MOR-05, MOR-07)

One canonical typed schema: physical plain values CLAP, normalized VST3, native editor, CLI and JSON; ranges/default, units/text/parse, stepped values and flags, stable IDs. Log mapping v=min*(max/min)^n for labeled positive ranges; linear else. Smooth continuous params per audio sample via exp(−1/(tau*fs)), deterministic snap near exact endpoints within 1e−8*max(1, range). PDE parameters evaluated at ticks/substeps with snapshot coefficients held over tick; geometry/readout morph next target then interpolate; note-rate controls sample-accurate targets. Finite host values clamped to valid range, nonfinite/malformed sets rejected. Strict state validates all fields. Stepped values round deterministically. All listed musical parameters automatable; inactive secondary controls retain value with UI explanation. No additional hidden DSP parameters.

| ID | Stable key / label | Physical domain | Default | Semantics |
|---:|---|---|---:|---|
|100|mode / Engine|0 Scan,1 Spectrum,2 Colony|0|next note|
|101|feed / Feed F|.01….08|.035|40ms, tick|
|102|kill / Kill k|.045….075|.060|40ms, tick|
|103|diffusion_u / Diffusion U|.08….24|.16|40ms, tick|
|104|diffusion_ratio / V:U|.25….75|.50|40ms, tick, show actual Dv|
|105|evolution / Evolution Rate|0…480 model t/s|180|40ms, tick; 0 stops PDE|
|106|freeze / Freeze Field|0/1|0|immediate pending policy; tick|
|107|seed / Seed|0…65535 integer|2026|reseed next tick; edit via host gesture|
|108|injection / Injection|0…1|.35|note-on snapshot|
|109|inject_radius / Injection Radius|2…6 cells integer|4|note-on|
|110|field_blend / Field Blend|0…1|.65|40ms, Scan/Spectrum|
|111|scan_path / Scan Path|0 Circle,1 Figure Eight,2 Trefoil Trace|0|tick, crossfade; Scan|
|112|scan_x / Scan Center X|0…1|.5|40ms, Scan|
|113|scan_y / Scan Center Y|0…1|.5|40ms, Scan|
|114|scan_radius / Scan Radius|.08….45 of grid|.32|40ms, Scan|
|115|width / Stereo Width|0…1|.3|40ms, all paths|
|116|anchor / Pitch Anchor|0…1|.2|20ms, all paths|
|117|spectral_tilt / Spectral Tilt|0…1.5|.25|40ms, Spectrum|
|118|colony_decay / Resonance Decay|.04…4s log|.7|40ms log, Colony|
|119|colony_inharm / Inharmonicity|0…1|.35|40ms, Colony|
|120|colony_excite / Activity Excitation|0…1|.65|40ms, Colony tick|
|121|attack_ms / Attack|2…10000ms log|25|stage-entry|
|122|decay_ms / Decay|2…10000ms log|350|stage-entry|
|123|sustain / Sustain|0…1|.75|10ms|
|124|release_ms / Release|2…20000ms log|1000|stage-entry|
|125|velocity / Velocity|0…1|.8|10ms|
|126|output_db / Output|−60…+6dB|−6|20ms linear amplitude|

Seed edit only reseeds if value changes; Reseed button increments seed modulo 65536 via actual host gesture, no hidden GUI-only RNG. To reset same seed, explicit host reset or reload preset; document. Field controls still shape other modes globally, engine-specific controls only affect relevant current/held voices. Avoid a forest of generic independent knobs; group engine-specific panel.

## 8. RT, event and thread contracts (MOR-05, MOR-06)

Engine owns field U/V, diffusion/candidate arrays, pending injection field, fixed readout FFT plan/scratch and mip tables, per-region stats, voices/residuals and ledger, counters. Prepare off RT, all arrays fixed/preallocated. Native callbacks and every reachable function (including FFT calls with prepared scratch, state/reset/flush, ABI event translation) zero heap allocations AND frees, no mutex/try_lock, unbounded spins, I/O, logging, formatting, spawn, panic or potentially blocking host calls. No realtime dependency on a background PDE/GUI/GPU. No adaptive solver step dropping or readout skipping merely to meet deadline. Bound per-tick work ≤16×4096 cell updates with two-species stencil, one separable 64×64 FFT, two 256-point forward Scan transforms and fixed inverse tables for both readouts, 16 region means. Bound per audio sample up to 8 voices/16 modal rotations for Colony plus residuals, interpolation/metering. Bound per note injection compact stencil, with event cap. Optimize profiled bottlenecks first, reuse scratch and precomputed neighbor/radial/phase/geometry constants; no giant new framework. Faults and overruns visible. Exact output for same admitted input/timeline/seed/reset/patch, irrespective of block boundaries same build/target/fs; long-horizon cross-platform bitwise identity not promised; compare invariants/short horizon and perceptual metrics. No process-dependent randomized hashing.

Canonical event offsets host frame indices. CLAP preserve delivered order at same offset; VST3 merge sorted parameter queues and note events by offset with stable tie: musical parameters ascending ID, mapped MIDI controllers next, notes delivered order. Verify against actual specs. 0-frame flush handles parameter updates offset zero with coherent query/save and no time advance/MIDI note mutation; unsupported performance events counted; offset==frames semantics per actual protocol (if admitted, defer to next rendered sample using bounded storage), test. Max 4096 event/point entries per process, bounded metadata/queue traversal, transactional validation; overbudget or malformed call cuts all voices/residuals/ledger/controllers and clears pending injections, skips event changes, maintains field/timeline progression for valid buffer frames (not admitted timeline for partition invariance); zero output for that call, record failure counter and recover next valid. Invalid buffer/layout error, safely zero writable output as contract permits. Larger-than-prepared valid blocks split internally keeping absolute timeline/event offsets, scratch bound; no resize. Malformed FFI pointer validation to extent safe within ABI; no panic unwinding. Controller param mappings separately stable IDs in VST3 (record in ADR), no MPE advertised.

State/GUI thread transport: audio thread alone owns mutable engine. Main thread parses/validates state and sends bounded fixed-size snapshot via audited lock-free SPSC/atomic ownership mechanism; document memory ordering, avoid non-atomic torn reads or audio-thread final reference drop. Coherent parameter query/save including pending zero-frame values; generation/sequence order successful load supersedes older pending automation, later events win; invalid load changes nothing. Apply active load complete patch atomically at start of next process block and request field reinitialization at next simulation tick (explicit contract), continuous params smooth as usual, held notes keep phases/envelopes/modes; seed-reset ordering §6. Main-thread save cannot block audio. No skipped audio on state contention. Only bounded telemetry may drop with gap counter, never drop admitted musical events silently. No GUI input changes solver other than actual host event timeline.

## 9. State, presets and user workflow (MOR-07, MOR-11)

Canonical UTF-8 JSON ≤64 KiB before parse, version 1 strict, all fields required:
```json
{
  "kind": "morphogenesis-state",
  "version": 1,
  "params": {
    "mode": 0, "feed": 0.035, "kill": 0.060, "diffusion_u": 0.16,
    "diffusion_ratio": 0.5, "evolution": 180.0, "freeze": 0, "seed": 2026,
    "injection": 0.35, "inject_radius": 4, "field_blend": 0.65,
    "scan_path": 0, "scan_x": 0.5, "scan_y": 0.5, "scan_radius": 0.32,
    "width": 0.3, "anchor": 0.2, "spectral_tilt": 0.25,
    "colony_decay": 0.7, "colony_inharm": 0.35, "colony_excite": 0.65,
    "attack_ms": 25, "decay_ms": 350, "sustain": 0.75, "release_ms": 1000,
    "velocity": 0.8, "output_db": -6
  }
}
```
Reject unknown/duplicate/missing keys, wrong kind/version, incorrect/nonintegral stepped types, out-of-range/nonfinite/trailing garbage/truncated/oversized atomically. Numeric round-trip preservation across format/OS. Preset wrapper `morphogenesis-preset` version 1 with same validated params, name ≤128 UTF-8 bytes, optional description ≤512 bytes; portable no external assets/scripts. State intentionally stores **recipe, not current chemical world** or voice states/phase/CC/counters/editor prefs: project recall and reset deterministically regenerate initial field, not snapshot mature field mid-performance. Make design explicit in UI/user guide; future "snapshot colony" format would require separate owner-approved design, not sneaked into v1. No unbounded serialization or disk access in audio. Atomic file save temp/rename on main thread, preserve old file on failure.

Ship ≥18 distinct hand-curated creative presets (≥6 each engine), plus optional reference/diagnostic fixtures not counted. Target names/directions to validate:
- **Scan:** Bioluminescence (warm pad), Living Reed (low lead), Labyrinth Choir (complex sustained), Blooming Glass (crystalline), Pulsing Coral (organic bass), Rupture (unstable/drone).
- **Spectrum:** Harmonic Garden (evolving organ), Ionic Cathedral (rich upper partials), Cellular Mist (subtle), Prismatic Colony (shimmer), Chemical Organ (playable keys), Crystal Lattice (dense spectral).
- **Colony:** Spore Bells (struck), Metallic Habitat (inharmonic pluck), Insectoid Cavern (organic resonances), Glass Germination (bell), Crumbling Shell (percussion), Symbiotic Pulse (evolving modal drone).
Names are placeholders, not guarantee of sound until reviewed. Choose parameters from actual solver regime survey and audition, not random padding. Include e.g. F=.035,k=.060 candidate, F=.030,k=.057 and F=.022,k=.051 as exploration, F=.014,k=.054 extinction diagnostic, not guaranteed on all seeds. At least half of creative presets Anchor=0 or ≤.1 and demonstrably audible field-derived output; don't artificially count pure sine as engine. Demonstrate default immediate useful tone and meaningful field timbre; if initially weak, tune the field path/seed/preset before adding generic source. Include examples where two keys modify different regions and later sustained notes change relative to no injection. Show contrast/drift/extinction in guide. No claims of controlled morph trajectory without measurement.

Offline test stimuli: original note/chord sequences low mid high e.g. MIDI 36,57,69,84, repeated/sustained and release, seed repeat, injection vs identical no-injection timeline, pitch bend/sustain, freeze/reseed, active state load. WAV direct production core, no normalization, dry synth first before optional authorized Mutation/Event Horizon host chain. Manifest patch/params, actual input events, fs, seed, model time, field stats, actual audible-band/A-weighted RMS, peaks, fault/protection, file hash, git revision; include field snapshots from same timeline. Gate human listening separately; numerical metrics not human judgment. If no audio device, report NOT RUN/owner review.

## 10. Editor and visualization (MOR-08)

Shared native egui/baseview dark scientific instrument. Initial approx 1100×700 logical px, minimum ~780×520 usable with scroll/reflow, resizable, 100–200% DPI. Prefer true simulation graphics over image assets. Native Win32/X11/XWayland host child. Generic host params work if graphics unavailable. Capture actual screens at min/default DPI, inspect for clipping.

- Prominent live square field view (U/V/Blend toggle, actual bounded concentration palette with labels and scale), six seed locations/actual injection overlays, path trace only for Scan; clickable field not needed v1 (MIDI injection is primary); no fake animation. Spectrum tab shows radial power or actual harmonic distribution, Colony tab sixteen tiles/active occupancy and resonances. Display evolving vs frozen vs fault/low contrast, model time, current F/k, Du/Dv, current effective Rate, tick counters. Visual palette does not modify simulation.
- Main panel Engine selects mode and displays next-note behavior; common Field controls Feed/Kill/Diffusions/Rate/Freeze/Seed/Reseed and Injection, state/preset selection; engine-specific controls grouped (Scan geometry, Spectrum tilt, Colony resonance/inharmonicity/excite), width/Anchor.
- Bottom ADSR, Velocity, Output, real stereo levels, actual waveform/spectrum selected voice/field readout (label target vs audio interpolation), voice count, protection and solver counters. Keyboard/focus navigation, drag/wheel/numeric editing, deliberate default reset and meaningful tooltips. Host gestures begin/perform/end; patch selection atomic host parameter/state path. No independent parameter store.
- Publish bounded real field telemetry from audio: pool fixed 64×64 u/v or downsampled snapshots with explicit dimensions, sample/tick ID, active/last valid scan parameters and actual stats, at most 20–30Hz from 60Hz ticks; fixed-capacity single-producer/single-consumer, drop on full, show gaps/counter, never render/copy unbounded maps in callback. Do not draw field advanced by GUI time. Idle display last actual field (or prepared initial field before activation labeled preview); UI open/close never alters simulation. Label field snapshot vs interpolation-delayed audible readout. Meters actual engine output. No GPU dependency beyond normal existing native editor.
- Tests actual pointer/keyboard/text, gestures, freeze/reseed, model latch, live field change, injection overlays/parameters, state restore, gaps, generic params, native child attach/detach/show/hide/reparent per ABI, DPI/resizing, parent clip regression (Windows), X11 close while drag/off-thread host callback regression, bounded event pump/watchdog, one-core test. UI closed vs open/telemetry drop renders identical audio.

## 11. Plugin adapters and rawDAWg host journey (MOR-09, MOR-10, MOR-14)

Common actual third-party instrument, no audio input, 1 stereo f32 planar output, 1 note/event input, no MIDI output (format note-end exceptions). Explicit reject unsupported arrangements/f64, advertise real instrument metadata, correct silence flags, lifecycle, zero latency/tail as §6. No hidden host-specific policies. Actual state bytes interoperable; editor shared. Use pinned CLAP/VST3 specs, not memory. Proper host main thread callbacks, pointer counts and valid ownership; no FFI panic/unwind.

CLAP: real clap_entry/factory/descriptor, lifecycle and input dialects, audio/note ports, params, state, latency/tail, GUI/timer where supported, gesture/flush/rescan, native wildcards and NOTE_END, accurate continue/sleep (continue while active field evolving even if silent; if stopped by host evolution necessarily stops), wake notes/params. VST3: actual GetPluginFactory, unique component/controller FUIDs, initialize/terminate/setupProcessing/setBusArrangements/setActive/setProcessing/process, normal param queue and note identities, sample offsets, mapped sustain/bend/CC where actual API supports, coherent active controller/processor state, correct COM ownership and IPlugView. No MPE/unsupported note expression.

Real dynamically loaded ABI tests exercise both formats: create/activate, stereo/f32 negotiation, timestamps/note/controller paths/mode/seed/load, process actual production audio, state flush/restore and core parity, note off/choke, tail, zero-frame, reset, independent instances, teardown, native GUI and allocation guard. Bit-exact when canonical parameter/inputs match; explicit tolerances for format conversions, test conversion itself; long nonlinear trajectories may differ after representational roundoff, compare short horizon and invariant stats as documented. Load actual packaged artifacts after unpack, verify identity/version, not a test-only substitute. Use installed/authorized official validators (clap-validator, Steinberg validator) and optionally pluginval; record version, actual command, failures/missing as open gates. Do not download/run unapproved executable.

Reference host: current unmodified rawDAWg revision/build isolated settings/catalog/home/plugin dirs and copied projects; scan both formats, verify instrument/metadata/no quarantine, create track, embedded editor, play notes/chord, measure signal and field injection, change host/UI controls, state save/reopen, freeze/reseed/undo where host supports, release and reset. Verify current actual live MIDI/bend/sustain/offline export behavior, not assume sibling historical limitations. Route into Event Horizon/Mutation if available as optional standard plugin chain. Use isolated Windows profile or disposable account and Linux X11/XWayland, capture real screenshots/audio where authorized. Independent host/validator where available. Report exact evidence, distinguish visible meter and heard audio. If host doesn't supply events/advances silence, document minimal standard-plugin reproduction; no sibling changes or fake “passed”.

## 12. Acceptance matrix

Independent reference implementation (small fixtures, separate direct stencil/DFT/closed-form oscillator, finer solver, not production calling itself). Production actual N and ABI tests with deterministic expected results. Retain PASS/FAIL/NOT RUN/BLOCKED, commit, OS/machine, commands/exit statuses, logs/results/artifacts. Explicitly mark thresholds prototypes until measured; failures require measured rationale and explicit TDD amendment, never weakening by convenience.

| Gate | Acceptance |
|---|---|
| MOR-01 PDE | Hand diffusion/reaction/feed fixtures, periodic boundaries, constant equilibrium, nonnegative u/v, mass proof/property and grid sweeps, dt-halving reference and bounded short horizon, initial seed/hash reproducibility, varied field statistics incl extinction, error/fault injection with old-field retention, no valid solver faults. |
| MOR-02 Interaction | Correct MIDI injection location/kernel, u→v mass preservation, simultaneous composition and radius/velocity/zero/freeze, tick offset, seed/load/reset chronological ordering, no injection from invalid/release, shared field memory changes later note's actual waveform, no wall-clock/GUI dependence. |
| MOR-03 Sonification | Scan bilinear/wrap/path/mean, known field produces expected waveform, spectral 2D direct DFT and Parseval/radial plane-wave test, stereo weights, mip scaling/masks/crossfade, Colony tile/damping/rotation/activity excitation and norm bound, no hidden carrier Anchor=0, constant field silence for Scan/Spectrum, Colony only field-driven decay/occupancy. |
| MOR-04 Musical/audio | Anchor=1 tuned f0 within 2 cents at MIDI low/mid/high in supported band, ±2 semitone bend within 3 cents after settling, field-only Scan and Spectrum frequency components fit harmonic model with measured sidebands, Colony matches ratio and decay, Width=0 exact dual mono, distinct sounds from same field, alias sweeps/high-rate reference and measured limits, bounded finite samples ≤.99, exact silence, default audible, no phase reset and no excessive protection. |
| MOR-05 Timeline/voices | Sample offsets and tick schedule exact, 1,7,64,127,256,511,1024/random partitions bit-identical same build/target/fs across all rates, same-sample ordering/flush/boundary/reseed/freeze, ledger/steals/late off/native wildcard/choke/sustain/reset, invalid events/fail-closed recovery and oversized supported blocks. |
| MOR-06 RT | zero allocations AND frees actual core and ABI process/reset/flush, including tick max steps, all modes, note storms, capture, field reset, active state and editor, no locks and bounded cost; dedicated benchmark targets §14. |
| MOR-07 State | Stable ids and schema fixture, invalid/duplicate/oversized rejected atomically, generation/active load/save/flush order, deterministic replay initial world, portable patch/preset across format/OS, multiple instance isolation and no transient world stored. |
| MOR-08 Editor | Actual UI gestures/params/presets, field and overlay from production, tabs and labels correctly explain freeze/anchor/low contrast, telemetry gap and GUI audio invariance, native Win32/X11 clipping/thread/resize/reopen, screenshots inspect. |
| MOR-09 CLAP | Real dynamic ABI, note/event lifecycle, params/state, instrument/stereo layout, latency/tail/sleep, editor, per-sample parity and allocator, validator. |
| MOR-10 VST3 | Real component/controller, queues/note/MIDI mapping/zero-frame, state/active order/format, silence/tail/latency, COM and IPlugView, parity/allocator and validator. |
| MOR-11 Factory | ≥18 distinct creative presets, 6/mode; dry WAVs/field snapshots and manifest, default immediate audio, meaningful actual field influence, A-weighted levels/fault/protection, human review separate. |
| MOR-12 Resilience | 30-min core and both real ABI worst-rate/automation/8-voice/field tick soak, huge valid parameter range, repeated reset/reseed/load and fault injection, no memory growth/ordinary faults/nonfinite, multiple instances, no GUI coupling. |
| MOR-13 Build/release | Native Linux and Win MSVC green CI fmt/clippy/tests/display/release build/package/smoke, exact archive payload/checksums, pins/licensing, release scripts negative tests and dry run. |
| MOR-14 Host | Isolated actual rawDAWg journey both formats, standard scan/play/editor/save/reopen/host automation if supported, independent host/validators, honest open gates if environment missing. |
| MOR-15 Listening | Owner hears actual output, Scan evolves and plays musically, Spectrum differs from Scan, Colony responds to actual activity, notes alter later timbre, mild/strong settings useful, no regular clicks/horrible gain or unexpected dead presets. Explicit review/sign-off before public release. |

Mutation tests must catch named defects: use in-place diffusion, wrong wrap/stencil, reversed feed/kill, omit positivity transfer/mass check, fake static field, ignore Seed/injection/Freeze, update per block instead of sample clock, disable band-limit or phase continuity, wrong 2D normalization, resonance without damping, invalid state accepted, lost note-offs, skip ABI/RT tests. Analyze survivors as equivalent/unreachable vs test gaps; don't aim for decorative mutation count. No test-only DSP or synthetic GUI pretending production. Check test inventory, no silent display/validator skip.

## 13. Tools, CI, packaging and licensing (MOR-13)

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
MOR_REQUIRE_DISPLAY=1 xvfb-run -a cargo test --workspace --locked --no-fail-fast
cargo build --workspace --release --locked
cargo xtask render --preset "Bioluminescence" --input chord --seconds 15 --out artifacts/bloom.wav
cargo xtask survey --out artifacts/survey
cargo xtask listen --out artifacts/listening --manifest docs/verification/listening-manifest.md
cargo xtask bench --seconds 10 --out docs/verification/bench.md
cargo xtask soak --minutes 30
cargo xtask package
cargo xtask abi-smoke --package dist/morphogenesis-0.1.0-linux-x86_64 --expect-version 0.1.0
cargo xtask install --from dist/morphogenesis-0.1.0-linux-x86_64
```
Survey runs actual solver off RT over finite parameter/seed sets, exports field snapshots/variance/time and readout metrics to guide presets. Render/listen through production engine, deterministic note fixture, optional sample rate/seed/timeline overrides, bounded duration/output, append release option, 32-bit float WAV, no normalization or audio device. Benchmark core and actual packaged adapters, soak separate core/ABI runs including active all-three-mode voices and maximum steps. Keep artifacts scratch unless requested. Package exact payload conventional CLAP and VST3 platform bundle paths, LICENSE, THIRD-PARTY-NOTICES.md, INSTALL.txt, SHA256SUMS; unpack and validate checksum/metadata/real ABI, refuse extra/malformed files. Explicit user-local installer, verify package, support isolated dirs, refuse overwrite unless --force; no admin, no auto-install. Ubuntu ~/.clap, ~/.vst3; Windows user Common CLAP/VST3 paths per sibling. Unsigned until owner decision, no runtime dependency/download.

Pin toolchain/crates/Actions, audit cargo deny licenses/sources and regenerate notices cargo about or verified equivalent. Linux Ubuntu 22.04 native Xvfb required for editor tests, Win2022 MSVC real native GUI tests (GNU cross-build not substitute); CI PR/main/manual, fmt/clippy, full tests and inventory, clipped-window and one-core thread regressions, release build/pkg/checksum/unpacked ABI smoke, script negative tests, license audit and informational benchmarks. All Python/source/log subprocess encodings UTF-8 explicit and tested; bounded OS pump, watchdog. Shared CI perf not dedicated hardware proof.

Release workflow mirror sibling: manual authorized dispatch bump/dry run or owner-pushed semver tag, require newest complete green CI for exact commit SHA, stamp version in disposable checkout, compare external locked dependency graph unchanged, build two native archives and ABI-smoke unpacked payload; publish only authorized and owner-signed musical gate, least privilege read default/publish write only, concurrency guard. Dry run no remote tag/release or branch writes. Negative tests failed/wrong CI, wrong version, altered lock graph, checksum and missing/extra payload; record actual dry run, no agent publishing without authorization.

## 14. Performance and implementation plan

Primary dedicated x64 target at 48kHz/256 frames (5.333ms deadline), worst admitted shared field Rate=480, all 16 substeps on tick, both stereo channels/FFT readouts, 8 voices including Colony, UI telemetry and representative automation: p99≤1.6ms, p99.9≤2.7ms, zero missed deadline over 10min; measure actual core and packaged ABI. Report tick-containing, non-tick blocks separately; 60Hz tick burst is real constraint and small buffer deadlines may be missed. Profile 48k/64, 96k/128, 192k/256 and 1/16-frame partitions, note storm/rate reset and repeated state separately; record p50/p95/p99/p99.9/max, deadline counts, CPU/compiler/platform/power/workload, allocations, field/mode configuration, tick rates/cell count and GUI. Bench shared CI informational. Fixed bound includes 16×4096 cell updates, row/column FFT, mip generation and per-note/modal work. Do not silently reduce grid, time step count, readout cadence, mode count, quality or voice count for benchmark. Profile and propose explicit review amendment if needed (e.g. justified staged equivalent computation or lower measured design cap). No speculative GPU/worker framework.

Implementation slices in order:
1. MOR-00 inspect Attractor/Mandelbrot actual code/ADRs/build; baseline workspace, IDs/schema/governance, CI, gate inventory and seed solver test plan.
2. MOR-01 shared numerical field and independent oracle, positivity/convergence/seed tests, offline pattern survey with regime and extinction fixtures. Verify first.
3. MOR-02 sample clock/injection with deterministic field memory. MOR-03/04 Scan readout/mip oscillator first, early playable dry renders and pitch/alias tests; prove genuine audible field signal.
4. Spectrum actual 2D FFT and radial mapping, then Colony region/resonance, early independent and stacked-note renders, test stability and meaningful engine differences. Do not grow model list.
5. MOR-05/06/07 full voice/event/RT/state, allocation and determinism, current field recall, CLI presets/listen; benchmark early.
6. MOR-09/10 actual thin instrument adapters, ABI/real package smoke both platforms; prove note/automation/state/latency parity.
7. MOR-08 real native shared editor/telemetry, screenshots, embedding regressions; MOR-11 curated factory sounds and survey/listening artifacts.
8. MOR-12/13 soak/mutation/perf/license/native CI/release dry run; MOR-14 actual isolated reference host journey.
9. MOR-15 owner listening, refine defective/inaudible presets, rerun impacted gates and check package/guide/evidence.

Each slice scope/invariants/failure model/accepted limitations/verification in ADR or implementation plan, tests first where practical, actual production engine and real packaged tests; update user guide, PROGRESS and docs/verification with exact pass/fail commands and next concrete action. Do not stop at plan or artificially split task for approval; continue independent work when environment blocked. Before context exhaustion record faithful handoff. No rewriting contract silently; propose measured explicit amendment. No endless speculative edge-case redesign outside admitted domain.

## 15. Release readiness, risks and preliminary experiment

Complete source, lockfile, fully functional editor, native packages both formats/OSes, creative presets/render manifest, docs, test/benchmark/validator/host evidence, CI and release tooling. Mandatory gate open means not release-ready; distinguish measured build-ready from publish-ready. Human listening review and owner authorization required. No fake PASS or release. Proposed decisions: shared 64×64 toroidal Gray–Scott field, 60Hz/maximum 16 substeps, three readout algorithms with fixed regional Colony proxy (not exact colony detection), 8 voices, explicit pitch anchor, reset-from-recipe state, no live grid/solver GPU/other PDE. Extinction/weak contrast legitimate; usefulness depends on mapping, presets and pitch stability. Main engineering risk is real-time tick work burst and audibility of slowly evolving field data.

**Preliminary numerical check, not implementation evidence:** an independent NumPy prototype of the specified split used N=64, dt=.5, Du=.16, Dv=.08 and six raised-cosine seeds (fixed centers near proposed initialization, radius 5, not the final Seed mixer). At model times 60/300/900/1800:
- F=.035 k=.060: std(v) .10579/.08463/.09709/.11117 (evolving);
- F=.030 k=.057: .12131/.11142/.10811/.10811 (substantial contrast);
- F=.060 k=.062: .07921/.06730/.06714/.06714 (settling pattern);
- F=.014 k=.054: .12652/.00001/~0/~0 (extinction).

Mass per cell stayed ≤1 for these runs; distinct trajectories are observed, not formal classifications. A separate T=5 run at F=.035,k=.060 with the same fixed perturbations against direct stencil RK4 at dt=.03125 gave joint relative L2 errors .01663, .00921, .00486 for split dt=.5,.25,.125; V-only errors .10612, .05873, .03102. This supports short-horizon convergence for one fixture, not the whole parameter envelope. Final deterministic initialization, readout, performance, full admitted stability and audio have NOT been validated. Use real production tests and human audition. A pretty field picture is not sufficient musical evidence.
