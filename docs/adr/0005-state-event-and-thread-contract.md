# ADR 0005 — State, event and thread contract

Status: accepted · 2026-12-30
Contract: TDD §6, §7, §8, §9, §11. Code: `crates/core/src/{engine,midi,voice,state,rt}.rs`, the adapters.

Much of this is Attractor's contract (its ADR 0005), kept because the same ledger, event buffer and transport are
used. What the shared field adds is marked **(field)**.

## Event model

Adapters translate protocol events into `mor_core::midi::EventKind`; the note and controller logic exists once, in
`voice.rs` and `engine.rs`.

| Event | Meaning |
|---|---|
| `NoteOn { origin, channel, key, note_id, velocity }` | a key goes down; `note_id` is −1 when the protocol gave none; velocity 0…1. **(field)** An admitted note-on with a positive dose adds to the pending injection |
| `NoteOff { origin, addr }` | a key goes up, subject to the pedal; `addr` may hold wildcards (−1). The envelope only |
| `NoteChoke { addr }` | silence the addressed notes at once, whatever their origin. **(field)** Never touches the field |
| `Param { id, plain }` | automation of a patch parameter in plain units |
| `PitchBend { channel, value }` | −1…1 of ±2 semitones, smoothed over 5 ms |
| `Sustain`, `AllNotesOff`, `AllSoundOff`, `ResetControllers` | CC64 (≥ 64 is down), CC123, CC120, CC121, per channel |

`origin` is `Midi` or `Native`; a key-up only ends a note of its own dialect, FIFO among the matches; chokes and
controllers act on every origin. `decode_midi1` applies "note-on with velocity 0 is a note-off".

## The sample timeline

For host sample `n`: events at offset `n` in buffer order → one step of every smoothed control → the field clock
(and, when it fires, the tick of ADR 0003) → sample `n` is rendered. So:

* a parameter event takes effect on the sample it arrives at; smoothed ones start gliding there;
* **(field)** a tick uses the chemistry, rate and geometry as smoothed *at that sample*; Freeze, Seed and Scan Path
  as they are after the events of that sample;
* a note-on at `n` starts its attack on an exact zero at `n` and is audible at `n + 1`; it reads Engine, Injection
  and Injection Radius at `n`, and the tile activities of the most recent completed readout (Colony);
* Attack, Decay and Release are read when their stage is entered.

Parameter scopes are in `params::Scope`: `Smoothed` (heard continuously), `SmoothedTick` (smoothed, read by the
tick), `Tick` (a switch the next tick observes), `StageEntry`, `NoteOn`. Smoothers run on every sample whether or
not anything sounds, with time constants from the schema (TDD §7), in the plain value except Output (linear gain)
and Resonance Decay (its logarithm); a glide ends on the exact target once within `1e−8·max(1, range)`.

## Admission (TDD §8)

Checked as a whole before anything is applied: the buffer must not have overflowed (4096 events), offsets must not
decrease, no offset may exceed the block length. An offset equal to the block length is applied after the last
sample, which is where offset 0 of the next call would be. A call that fails is rejected (ADR 0002). **(field)**
The rejected call's frames still advance the clock and the field. A zero-frame call is a parameter flush: automation
is applied in order (a Seed change in it schedules a reseed and discards the pending injection like any other),
performance events are ignored and counted, no time passes.

## Tie order at one offset

* **CLAP** delivers one ordered list; it is taken as is.
* **VST3** delivers one queue per parameter and one event list. The adapter pushes every point and event with a rank
  and sorts once (`EventBuffer::sort`, in place, in preallocated memory) by `(offset, rank, push order)`: patch
  parameters by ascending ID (100…139), then the mapped controllers by their parameter ID (1000…1079), then notes in
  list order.

**(field)** The order matters more here than in the siblings: "Seed, then note" keeps the note's injection for the
new field, "note, then Seed" drops it. With VST3 a Seed point and a note at one offset are therefore always "Seed,
then note". An equivalent CLAP sequence written in that order produces the same samples.

## Notes and ownership

Attractor's rules, unchanged: 8 voices, 16 residual slots, a ledger of 4096 logical notes with tombstones;
allocation is the lowest free slot, else the releasing voice with the lowest envelope, else the oldest; a stolen
voice fades over 32 samples in a residual with its own identity; CC123 releases the channel and lifts its pedal;
CC120 silences it; CC121 centres the bend and lifts the pedal; a full ledger fails closed. There is no per-voice
solver, so there is no solver fault per voice; a non-finite voice contribution (never expected) ends the voice
through a residual. **(field)** A valid note-on that steals a voice still injects; a note-on that the full ledger
refuses does not, and the pending injection is dropped with everything else.

Engine (mode) is latched at note-on; sounding notes keep theirs and go on reading the shared field through it.

## State load and reset on a running engine

* **Load** (`Engine::restore`, taken from the mailbox at the start of a block): every parameter is set as by
  automation at offset 0 (continuous ones glide); the pending injection is dropped; **(field)** the field is
  re-created from the patch's seed on the next tick *even if the seed did not change*, because a state is a recipe.
  Held notes keep engine, phase and envelope and crossfade to the new readout over one tick. Notes after the load
  inject into the new field.
* **Reset** (`Engine::reset`): voices, residuals, ledger, pedals, bends, the note serial and pending note ends are
  cleared; every smoother jumps to its target; **(field)** the field is written from the patch's seed at once, the
  clock, the credit, the pending injection, the marks, the fault latch and all counters start over, and the
  readouts are measured on the new field. The patch is kept. A reset engine renders exactly like a new one.
* To restart the field with the same seed from the editor: the host's reset, reloading the preset, or Reseed twice
  to return (the guide says so). Seed edits reseed only when the value changes.

## Thread ownership and transport (`rt.rs`)

The audio thread alone owns and mutates the `Engine`, and with it the field. Everything that crosses to or from it
is atomics, bounded, and wait-free on the audio side.

| Type | Direction | Semantics |
|---|---|---|
| `SharedParams` | any → any | the patch as 40 atomics: what the host reads back and what a state save writes |
| `EditBacklog` → `EditQueue` | editor → audio (and host) | bounded, ordered edits with begin/value/end; gesture pairs are never broken; the backlog is behind a mutex the audio thread never touches, the queue is a lock-free SPSC |
| `RestoreMailbox` | main → audio | a whole validated patch plus a tag under a sequence lock over atomics; the audio thread reads one complete post or nothing; the latest post wins |
| `SharedMeter` | audio → editor | 27 words under a sequence lock; peaks accumulate until read; the reader never waits |
| `Telemetry` | audio → editor | **(field)** a ring of 4 field frames (`FrameRing`, 9 136 atomic 32-bit words each) and the scope ring of 16 384 output frames; skipped entirely unless an editor has enabled it; what does not fit is dropped and counted, and the next frame that fits carries `AFTER_GAP` |

Memory ordering: a producer writes its cells with `Relaxed` stores and publishes them with one `Release` store of
the tail; the consumer `Acquire`-loads the tail before reading. Every cell is an atomic, so a reader can never see a
torn value, and a frame becomes visible only after its last word. The audio thread never drops the last reference
to anything: the rings, mailbox and stores are owned by the plugin instance for its lifetime.

* **Generations.** Every restore increments a counter; every editor edit carries its value. A value older than the
  patch it would be applied to is dropped; one made after a restore the audio thread has not taken waits for it.
* **Authority.** Host automation is the base value at each sample; editor gestures go through the protocol's
  begin/perform/end. A successful load supersedes older pending values; later automation wins. An invalid load
  leaves the patch and everything pending untouched.
* **Rejected calls and the store.** Values carried by a rejected call were not applied and must not be published.
* **(field) Field frames.** Every second tick (30 per second) the engine marks a frame as due. After `process`, the
  adapter's `Telemetry::publish(&mut engine)` copies the committed `u` and `v` (as `f32`), the tile activities and
  their last change, the harmonic amplitudes of both channels, the target Scan and Spectrum waveforms, the eight
  injection marks, statistics, flags, the tick, the sample count and the model time into a ring slot: at most one
  frame per call, 9 136 relaxed stores. The editor draws that copy and nothing else; it never advances a field. The
  "due" mark is the only thing publishing writes into the engine, and the audio never reads it: audio with the
  editor open, closed or starved is bit-identical (`rt::tests::telemetry_publishes_the_real_field_and_marks_a_loss`).
* **(field) Idle and sleep.** `Engine::is_idle()` is true only when nothing sounds, no control glides, the field is
  at rest (frozen, rate 0 or paused by a fault), nothing is pending and the readouts have settled on it. An
  evolving field is never idle: the CLAP adapter returns `CONTINUE` in exact silence, which is not a tail. If the
  host stops calling, the chemistry stops; nothing catches up. The tail is infinite while a key or pedal holds a
  note, otherwise `ceil(20·f_s) + 1 + 32` frames. Latency is 0.

## State and preset documents (`state.rs`)

Canonical UTF-8 JSON, at most 64 KiB, version 2 (version 1 is read with the same strictness over its 27 keys: ADR 0006), strict: exactly `kind`, `version`, `params` (and `name`, optional
`description` for a preset); all 40 keys; finite numbers in range; whole numbers for the five discrete parameters
(written as integers); no unknown, missing or duplicate key at any level; nothing clamped, rounded or defaulted.
Parsing builds a new value before anything is applied. Numbers are written in their shortest exact form and read
with `float_roundtrip`, so a document round-trips bit for bit across formats and systems. A document holds the
recipe and nothing else: no field cells, voices, phases, controllers, counters or editor preferences (TDD §9); a
"snapshot of the colony" format would be a separate, owner-approved design.

## Format adapters: what each one decides (2026-12-30)

Both translate into `EventKind`, call `Engine::process` once per host call (also for a call they know will be
rejected, so the field stays on its timeline), publish what the host reads back after the call from the events the
engine accepted, publish the meter on every call (the editor shows "audio not running" when it stops arriving) and a
field frame when one is due, report latency 0 and `Engine::tail()`, and mark output as silent only for calls whose
samples were all exactly zero. Neither has per-block scratch, so a block larger than the prepared maximum goes
straight to the engine.

**CLAP (`crates/clap`)**

* *Budget.* A host input list longer than 4096 events of any kind is rejected without being traversed.
* *`NOTE_END`.* Sent only for notes that arrived as CLAP note events. For a note that carried a note ID: one
  `NOTE_END` with that ID when its voice (or its residual) ends, as in Attractor. **For a note without an ID
  (`note_id = −1`) this adapter deviates from Attractor:** the end is reported only when no other CLAP voice of that
  channel and key still sounds, and at most once per channel and key per call. Reason: CLAP's `events.h` (read at tag
  1.2.2 from the upstream repository as text; the pinned `clap-sys` 0.5.0 carries the constants but not the prose)
  says a host without note IDs keeps "a unique voice on NOTE_ON event for a given port, channel and key" and ends it
  on `NOTE_END` for that port, channel and key; one `NOTE_END` per overlapping ID-less note would end the host's one
  voice while another note of the key still sounds. Known limit: when two such notes of one key end inside one call
  the event carries the frame of the first. Notes that arrived as MIDI get no `NOTE_END`.
* *Sleep.* `process` returns `CONTINUE` whenever the engine is not idle — **including an evolving field with exactly
  zero output**, which is not a tail — and `SLEEP` only when the engine is idle and nothing is owed: no note end, no
  edit, no panic request, **and no state load the audio thread has not taken yet** (a load slept on would delay the
  new field until the next note). A flush that leaves the engine not idle, an editor edit, a state load and the
  panic button request processing. When the host stops calling, the chemistry stops.
* *Reset.* `reset` is `Engine::reset()`, and publishes the tail, the meter and a field frame at once.
* *Flags.* Engine, Freeze, Seed, Injection Radius and Scan Path are stepped; Engine and Scan Path are also
  enumerations.
* *Stepped values.* A fractional value sent to a stepped parameter is **rounded** (TDD §7, the one schema), in
  value, text and state. CLAP's `params.h` describes stepped values as cast to integer (truncation); a host that
  sends fractions to a stepped parameter would differ for fractions of ½ and above. Accepted: hosts send whole
  values for stepped parameters, and one rule for both formats matters more.

**VST3 (`crates/vst3`)**

* *Order.* Parameter points, controller points and note events are merged with `EventBuffer::push_ranked` and
  `sort`: by sample offset, then patch parameters in ascending ID, then the hidden MIDI-controller parameters in
  ascending ID, then note events in list order. The bindings give no cross-stream order, so this is the adapter's
  definition (TDD §8).
* *Budget.* At most 120 parameter queues (40 parameters and 80 controller parameters) and 4097 examined points and
  events per call; beyond that the call is rejected. A negative sample offset is outside the block.
* *Setup.* A refused `setupProcessing` (a fractional, non-finite or out-of-range rate, 64-bit samples, a block size
  below 1) **blocks activation**: `setActive(1)` fails and `process` renders flagged silence until a supported setup
  arrives. Activating at an older rate would mean a wrong pitch and a wrong field clock.
* *Lifecycle.* A fresh engine, and with it a fresh field from the seed, comes with `setActive(1)`.
  `setProcessing(true)` requests `Engine::release_all` at the start of the next call: keys and pedals are let go and
  the field carries on. Nothing in VST3 maps to `Engine::reset()`; a host may suspend processing, and the field then
  stops.
* *Editor edits.* They go to the host with `beginEdit` / `performEdit` / `endEdit` and come back as parameter queues.
* *MIDI controllers.* `IMidiMapping` maps pitch bend (controller 129), CC64, CC120, CC121 and CC123 of each of the 16
  channels to the hidden parameters `1000 + 5·channel + k` (ADR 0001): bend is `2n − 1` of ±2 semitones, sustain is
  down from `n ≥ ½`, any point of the other three is the message.
* *Parameters.* Step counts: Engine 2, Freeze 1, Seed 65535, Injection Radius 4, Scan Path 2; Engine and Scan Path
  are lists. Unit strings are empty because the value text already carries the unit. Logarithmic parameters do not
  survive the normalized round trip bit for bit (0.7 s returns as 0.7000000000000001); the editor therefore
  recognises a factory preset with a tolerance.
