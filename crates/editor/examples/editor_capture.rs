//! Captures the real editor for the verification screenshots (MOR-08).
//!
//! Opens the production [`EditorWindow`] on an X11 display with a
//! [`LoopbackPort`] that a real [`Engine`] feeds: a thread plays a short
//! performance, processes audio block by block and publishes the field
//! frames, the scope and the meter exactly as an adapter does. After a few
//! seconds the window's own pixels are saved with ImageMagick's `import`.
//! Nothing on the picture is drawn for the occasion.
//!
//! ```text
//! LIBGL_ALWAYS_SOFTWARE=1 cargo run --release -p morphogenesis-editor --example editor_capture -- \
//!     OUT.png [--size 1100x700] [--scale 1.0] [--engine scan|spectrum|colony] [--warm SECONDS] [--preview] [--frozen]
//!     [--factory]
//! ```
//!
//! The patch is the schema defaults with the chosen engine, or with
//! `--factory` the first factory preset of that engine.
//! `--warm` is audio processed before the window opens (the field's age);
//! `--preview` starts no audio thread at all (the editor then shows the
//! labelled preview of the initial field). X11 only; needs `xwininfo` and
//! `import` on the path.

fn main() {
    #[cfg(target_os = "linux")]
    linux::run();
    #[cfg(not(target_os = "linux"))]
    eprintln!("editor_capture needs an X11 display: run it on Linux");
}

#[cfg(target_os = "linux")]
mod linux {
    use mor_core::engine::{Engine, PrepareSpec};
    use mor_core::midi::{EventBuffer, EventKind, NoteAddr, Origin};
    use mor_core::params::{ParamId, ParamValues, DESCRIPTORS};
    use mor_core::presets::FACTORY;
    use mor_editor::{EditorWindow, HostHooks, LoopbackPort, ParentWindow};
    use std::process::Command;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    const RATE: f64 = 48_000.0;
    const BLOCK: usize = 256;

    struct Options {
        out: String,
        size: (u32, u32),
        scale: f64,
        engine: f64,
        warm: f64,
        preview: bool,
        frozen: bool,
        factory: bool,
    }

    fn options() -> Options {
        let mut o = Options {
            out: String::new(),
            size: mor_editor::INITIAL_SIZE,
            scale: 1.0,
            engine: 0.0,
            warm: 6.0,
            preview: false,
            frozen: false,
            factory: false,
        };
        let mut args = std::env::args().skip(1);
        while let Some(a) = args.next() {
            let mut value = |name: &str| args.next().unwrap_or_else(|| panic!("{name} needs a value"));
            match a.as_str() {
                "--size" => {
                    let v = value("--size");
                    let (w, h) = v.split_once('x').expect("--size WIDTHxHEIGHT");
                    o.size = (w.parse().expect("width"), h.parse().expect("height"));
                }
                "--scale" => o.scale = value("--scale").parse().expect("scale"),
                "--engine" => o.engine = ParamId::Mode.desc().parse_plain(&value("--engine")).expect("scan, spectrum or colony"),
                "--warm" => o.warm = value("--warm").parse().expect("seconds"),
                "--preview" => o.preview = true,
                "--frozen" => o.frozen = true,
                "--factory" => o.factory = true,
                other if o.out.is_empty() && !other.starts_with("--") => o.out = other.to_owned(),
                other => panic!("unknown argument {other}"),
            }
        }
        assert!(!o.out.is_empty(), "give the PNG to write");
        o
    }

    fn output(program: &str, args: &[&str]) -> String {
        let out = Command::new(program).args(args).output().unwrap_or_else(|e| panic!("{program}: {e}"));
        assert!(out.status.success(), "{program} {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// The first `0x…` number in `line`.
    fn window_id(line: &str) -> Option<u32> {
        let hex = line.split_whitespace().find_map(|w| w.strip_prefix("0x"))?;
        u32::from_str_radix(hex.trim_end_matches(|c: char| !c.is_ascii_hexdigit()), 16).ok()
    }

    /// The performance: a low chord, then single notes over it, repeating
    /// every eight seconds. Events for the block that starts at `block`.
    fn perform(block: u64, events: &mut EventBuffer) {
        let per_second = (RATE / BLOCK as f64) as u64;
        let phrase = block % (8 * per_second);
        let on = |key: u8, velocity: f32| EventKind::NoteOn { origin: Origin::Midi, channel: 0, key, note_id: -1, velocity };
        let off = |key: u8| EventKind::NoteOff { origin: Origin::Midi, addr: NoteAddr::key(0, key) };
        let score: [(u64, u8, f32, u64); 7] = [
            (0, 45, 0.9, 7 * per_second),
            (per_second / 4, 52, 0.7, 7 * per_second),
            (per_second / 2, 60, 0.8, 6 * per_second),
            (2 * per_second, 67, 1.0, 2 * per_second),
            (3 * per_second, 74, 0.6, 2 * per_second),
            (4 * per_second + 30, 81, 0.9, per_second),
            (5 * per_second + 60, 38, 1.0, 2 * per_second),
        ];
        for (start, key, velocity, length) in score {
            if phrase == start {
                events.push(0, on(key, velocity));
            }
            if phrase == start + length {
                events.push(0, off(key));
            }
        }
    }

    pub fn run() {
        let o = options();
        let mode = mor_core::params::Mode::from_plain(o.engine);
        let mut values = ParamValues::default().with(ParamId::Mode, o.engine);
        if o.factory {
            values = FACTORY.iter().find(|p| p.mode() == mode).expect("a factory preset of that engine").values();
        }
        if o.frozen {
            values.set(ParamId::Freeze, 1.0);
        }
        let port = Arc::new(LoopbackPort::new(&values, true));
        let stop = Arc::new(AtomicBool::new(false));
        let warmed = Arc::new(AtomicBool::new(o.preview));

        // The "audio thread": the production engine, published the way an adapter publishes it.
        let audio = (!o.preview).then(|| {
            let (port, stop, warmed, warm) = (port.clone(), stop.clone(), warmed.clone(), o.warm);
            std::thread::spawn(move || {
                let mut engine = Engine::new(PrepareSpec { sample_rate: RATE, max_block: BLOCK }, &values).expect("engine");
                let mut events = EventBuffer::new();
                let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
                let warm_blocks = (warm * RATE / BLOCK as f64) as u64;
                let mut started = Instant::now();
                let mut block = 0u64;
                while !stop.load(Ordering::Acquire) {
                    events.clear();
                    // What the editor (or this program's patch) asks for reaches the engine as automation.
                    let patch = port.params.snapshot();
                    for d in DESCRIPTORS.iter() {
                        if patch.get(d.id) != engine.values().get(d.id) {
                            events.push(0, EventKind::Param { id: d.id, plain: patch.get(d.id) });
                        }
                    }
                    perform(block, &mut events);
                    engine.process(&events, &mut l, &mut r);
                    if let (Some(t), Some(m)) = (port.telemetry.as_ref(), port.meter.as_ref()) {
                        t.publish(&mut engine);
                        m.publish(&engine.take_meter());
                    }
                    block += 1;
                    // The warm-up runs as fast as it can; after it, real time.
                    if block == warm_blocks {
                        started = Instant::now();
                        warmed.store(true, Ordering::Release);
                    }
                    if block > warm_blocks {
                        let due = Duration::from_secs_f64((block - warm_blocks) as f64 * BLOCK as f64 / RATE);
                        if let Some(wait) = due.checked_sub(started.elapsed()) {
                            std::thread::sleep(wait.min(Duration::from_millis(20)));
                        }
                    }
                }
            })
        });

        // The window opens on a field of the asked age, with audio running in real time from then on.
        while !warmed.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let root =
            window_id(output("xwininfo", &["-root"]).lines().find(|l| l.contains("Window id")).expect("root window")).expect("root id");
        let physical = ((o.size.0 as f64 * o.scale).round() as u32, (o.size.1 as f64 * o.scale).round() as u32);
        let wake = Arc::new(AtomicBool::new(false));
        let hooks = HostHooks {
            call_main_thread: Some(Box::new({
                let wake = wake.clone();
                move || wake.store(true, Ordering::Release)
            })),
            ..HostHooks::default()
        };
        let window =
            EditorWindow::open(ParentWindow::X11(root), physical, true, Some(o.scale), port.clone(), hooks).expect("editor window");

        let pump = |seconds: f64| {
            let until = Instant::now() + Duration::from_secs_f64(seconds);
            while Instant::now() < until {
                if wake.swap(false, Ordering::AcqRel) {
                    window.host_main_thread_callback();
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        pump(3.0);
        let tree = output("xwininfo", &["-root", "-tree"]);
        let size = format!("{}x{}", physical.0, physical.1);
        let line = tree
            .lines()
            .find(|l| l.contains(mor_core::PRODUCT_NAME) && l.contains(&size))
            .or_else(|| tree.lines().find(|l| l.contains(&format!(" {size}+"))))
            .unwrap_or_else(|| panic!("no window of {size} found in:\n{tree}"));
        let id = window_id(line).expect("window id");
        let status = Command::new("import").args(["-window", &format!("0x{id:x}"), &o.out]).status().expect("import");
        assert!(status.success(), "import failed");
        println!("captured window 0x{id:x} ({size} physical, scale {}) -> {}", window.scale(), o.out);
        pump(0.2);
        window.close();
        stop.store(true, Ordering::Release);
        if let Some(t) = audio {
            t.join().expect("audio thread");
        }
    }
}
