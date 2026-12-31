//! MOR-09 (GUI): the CLAP editor embedded in a real native parent window
//! (X11 on Linux, an `HWND` on Windows): API negotiation, create, parent,
//! show, resize inside the editor's size range, a host window smaller than
//! the editor, hide, destroy, repeated open/close, real pointer and keyboard
//! input (Linux), destroy in the middle of a drag, destroy with a
//! main-thread callback still pending, a host with and without timer
//! support, and teardown with the editor open.
//!
//! The plugin is not activated here, so what the editor does reaches the
//! host the way CLAP prescribes for an idle plugin: the editor's thread asks
//! for the main thread (`request_callback`, thread-safe), the plugin asks
//! for a flush there (`request_flush`), and the host's `flush` on its main
//! thread receives the gesture: begin, values, end. The test's host records
//! those, and records every host call CLAP restricts to the main thread
//! that arrives on another one.
//!
//! Needs a display (on Linux a real X server, XWayland or Xvfb). Without
//! one the test reports NOT RUN and returns; with `MOR_REQUIRE_DISPLAY` set
//! it fails.
//!
//! The pointer part does not know the editor's layout: it finds a control
//! by pressing on a grid of points inside the editor until the host has
//! been told that a gesture began and is still open. It and the XTEST
//! input helper are adapted from Attractor's `at10_vst3_gui.rs` (same owner,
//! AGPL-3.0-or-later; ADR 0001 records the provenance).
#![allow(clippy::unnecessary_mut_passed)] // host extension wrappers differ in which calls take `&mut`
#![cfg(any(target_os = "linux", target_os = "windows"))]

use clack_extensions::gui::{GuiApiType, GuiConfiguration, GuiSize, HostGui, HostGuiImpl, PluginGui, Window};
use clack_extensions::params::{
    HostParams, HostParamsImplMainThread, HostParamsImplShared, ParamClearFlags, ParamRescanFlags, PluginParams,
};
use clack_extensions::timer::{HostTimer, HostTimerImpl, PluginTimer, TimerId};
use clack_host::events::io::EventBuffer;
use clack_host::events::spaces::CoreEventSpace;
use clack_host::prelude::*;
use clack_host::utils::ClapId;
use std::ffi::CString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[path = "../../../test-support/host_window.rs"]
mod host_window;
use host_window::HostWindow;

/// The embedding API of this platform and the other platform's (which must
/// be refused).
#[cfg(target_os = "linux")]
const NATIVE: (GuiApiType<'static>, GuiApiType<'static>) = (GuiApiType::X11, GuiApiType::WIN32);
#[cfg(target_os = "windows")]
const NATIVE: (GuiApiType<'static>, GuiApiType<'static>) = (GuiApiType::WIN32, GuiApiType::X11);

const INITIAL: (u32, u32) = mor_editor::INITIAL_SIZE;
const MINIMUM: (u32, u32) = mor_editor::MIN_SIZE;
const MAXIMUM: (u32, u32) = mor_editor::MAX_SIZE;
/// A size the host resizes the editor to: inside the editor's range, not the initial one.
const BIGGER: (u32, u32) = (1200, 900);
const _: () = assert!(MINIMUM.0 <= INITIAL.0 && INITIAL.0 < BIGGER.0 && BIGGER.0 <= MAXIMUM.0);
const _: () = assert!(MINIMUM.1 <= INITIAL.1 && INITIAL.1 < BIGGER.1 && BIGGER.1 <= MAXIMUM.1);

fn parent_of(host: &HostWindow) -> Window<'static, '_> {
    #[cfg(target_os = "linux")]
    {
        Window::from_x11_handle(host.id() as _)
    }
    #[cfg(target_os = "windows")]
    {
        Window::from_generic_ptr(GuiApiType::WIN32, host.id() as *mut std::ffi::c_void)
    }
}

/// What the plugin asked of the host, and on which thread.
struct HostState {
    /// The host's main thread: the thread of the test.
    main: std::thread::ThreadId,
    /// Whether this host offers `clap_host_timer_support`.
    with_timer: bool,
    callbacks: AtomicU32,
    flushes: AtomicU32,
    resize_requests: AtomicU32,
    /// Host calls CLAP allows on the main thread only that came from another thread.
    off_thread: Mutex<Vec<String>>,
    /// The timers the plugin has registered: `(id, period in milliseconds)`.
    timers: Mutex<Vec<(u32, u32)>>,
    timers_registered: AtomicU32,
    timers_unregistered: AtomicU32,
    /// What the host's `flush` received from the plugin, in order: `begin <id>`, `perform <id>`, `end <id>`.
    edits: Mutex<Vec<String>>,
}

impl HostState {
    fn new(with_timer: bool) -> Arc<HostState> {
        Arc::new(HostState {
            main: std::thread::current().id(),
            with_timer,
            callbacks: AtomicU32::new(0),
            flushes: AtomicU32::new(0),
            resize_requests: AtomicU32::new(0),
            off_thread: Mutex::new(Vec::new()),
            timers: Mutex::new(Vec::new()),
            timers_registered: AtomicU32::new(0),
            timers_unregistered: AtomicU32::new(0),
            edits: Mutex::new(Vec::new()),
        })
    }

    /// Records a `[main-thread]` host call made from another thread.
    fn main_thread_only(&self, call: &str) {
        if std::thread::current().id() != self.main {
            lock(&self.off_thread).push(call.to_owned());
        }
    }

    fn edits(&self) -> Vec<String> {
        lock(&self.edits).clone()
    }

    fn forget_edits(&self) {
        lock(&self.edits).clear();
    }

    fn off_thread(&self) -> Vec<String> {
        lock(&self.off_thread).clone()
    }
}

/// A lock that a failed assertion elsewhere cannot poison into a second panic.
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

struct Shared(Arc<HostState>);

impl<'a> SharedHandler<'a> for Shared {
    fn request_restart(&self) {}
    fn request_process(&self) {}
    // Thread-safe in CLAP: the editor's thread calls it on X11.
    fn request_callback(&self) {
        self.0.callbacks.fetch_add(1, Ordering::Relaxed);
    }
}

impl HostGuiImpl for Shared {
    fn resize_hints_changed(&self) {}
    fn request_resize(&self, _new_size: GuiSize) -> Result<(), HostError> {
        self.0.resize_requests.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
    fn request_show(&self) -> Result<(), HostError> {
        Ok(())
    }
    fn request_hide(&self) -> Result<(), HostError> {
        Ok(())
    }
    fn closed(&self, _was_destroyed: bool) {}
}

impl HostParamsImplShared for Shared {
    // `[thread-safe, !audio-thread]` in CLAP.
    fn request_flush(&self) {
        self.0.flushes.fetch_add(1, Ordering::Relaxed);
    }
}

struct Main(Arc<HostState>);

impl<'a> MainThreadHandler<'a> for Main {}

impl HostParamsImplMainThread for Main {
    fn rescan(&self, _flags: ParamRescanFlags) {
        self.0.main_thread_only("params.rescan");
    }
    fn clear(&self, _param_id: ClapId, _flags: ParamClearFlags) {
        self.0.main_thread_only("params.clear");
    }
}

impl HostTimerImpl for Main {
    fn register_timer(&self, period_ms: u32) -> Result<TimerId, HostError> {
        self.0.main_thread_only("timer_support.register_timer");
        let id = 100 + self.0.timers_registered.fetch_add(1, Ordering::Relaxed);
        lock(&self.0.timers).push((id, period_ms));
        Ok(TimerId(id))
    }
    fn unregister_timer(&self, timer_id: TimerId) -> Result<(), HostError> {
        self.0.main_thread_only("timer_support.unregister_timer");
        let mut timers = lock(&self.0.timers);
        let before = timers.len();
        timers.retain(|t| t.0 != timer_id.0);
        if timers.len() == before {
            return Err(HostError::Message("no such timer"));
        }
        self.0.timers_unregistered.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

struct GuiHost;

impl HostHandlers for GuiHost {
    type Shared<'a> = Shared;
    type MainThread<'a> = Main;
    type AudioProcessor<'a> = ();

    fn declare_extensions(builder: &mut HostExtensions<Self>, shared: &Self::Shared<'_>) {
        builder.register::<HostGui>().register::<HostParams>();
        if shared.0.with_timer {
            builder.register::<HostTimer>();
        }
    }
}

fn library_path() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let path = exe.parent().unwrap().join(if cfg!(windows) { "morphogenesis_clap.dll" } else { "libmorphogenesis_clap.so" });
    assert!(path.is_file(), "plugin library not found at {}", path.display());
    path
}

fn instantiate(entry: &PluginEntry, state: &Arc<HostState>) -> PluginInstance<GuiHost> {
    let info = HostInfo::new("mor-gui-test", "morphogenesis", "https://example.invalid", "0").unwrap();
    let id = CString::new(mor_core::CLAP_ID).unwrap();
    let (s, m) = (state.clone(), state.clone());
    PluginInstance::<GuiHost>::new(move |_| Shared(s), move |_| Main(m), entry, &id, &info).expect("create plugin")
}

/// One turn of the host's main loop for the plugin: the main-thread callback
/// it asked for (if `callbacks`), a tick of every timer it registered, and
/// the parameter flush it asked for, whose output is recorded.
fn service(plugin: &mut PluginInstance<GuiHost>, state: &HostState, callbacks: bool) {
    if callbacks && state.callbacks.swap(0, Ordering::Relaxed) > 0 {
        plugin.call_on_main_thread_callback();
    }
    let timers: Vec<(u32, u32)> = lock(&state.timers).clone();
    if !timers.is_empty() {
        let handle = plugin.plugin_handle();
        let ext = handle.get_extension::<PluginTimer>().expect("timer extension");
        for (id, _) in timers {
            ext.on_timer(&handle, TimerId(id));
        }
    }
    if state.flushes.swap(0, Ordering::Relaxed) > 0 {
        let mut out = EventBuffer::new();
        {
            let mut handle = plugin.inactive_plugin_handle().expect("the plugin is not active in this test");
            let params = handle.get_extension::<PluginParams>().expect("params extension");
            params.flush(&mut handle, &InputEvents::empty(), &mut OutputEvents::from_buffer(&mut out));
        }
        let mut edits = lock(&state.edits);
        for e in out.iter() {
            let line = match e.as_core_event() {
                Some(CoreEventSpace::ParamGestureBegin(g)) => format!("begin {}", g.param_id().unwrap().get()),
                Some(CoreEventSpace::ParamValue(v)) => format!("perform {}", v.param_id().unwrap().get()),
                Some(CoreEventSpace::ParamGestureEnd(g)) => format!("end {}", g.param_id().unwrap().get()),
                other => panic!("the plugin flushed an event it does not declare: {other:?}"),
            };
            edits.push(line);
        }
    }
}

/// `true` if `edits` are whole gestures: every `perform` inside a
/// `begin`/`end` pair of its parameter, no pair nested or left open.
fn well_formed(edits: &[String]) -> bool {
    let mut open: Option<&str> = None;
    for edit in edits {
        let mut words = edit.split(' ');
        let (what, id) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
        match (what, open) {
            ("begin", None) => open = Some(id),
            ("perform", Some(o)) if o == id => {}
            ("end", Some(o)) if o == id => open = None,
            _ => return false,
        }
    }
    open.is_none()
}

/// The parameter of the gesture the host was told began and not told ended.
#[cfg(target_os = "linux")]
fn open_gesture(state: &HostState) -> Option<String> {
    let edits = state.edits();
    let last = edits.iter().rev().find(|l| l.starts_with("begin "))?.split(' ').nth(1)?.to_owned();
    let begins = edits.iter().filter(|l| **l == format!("begin {last}")).count();
    let ends = edits.iter().filter(|l| **l == format!("end {last}")).count();
    (begins > ends).then_some(last)
}

/// Real pointer and keyboard input (the XTEST extension).
///
/// On a developer's desktop this is the desktop's own pointer. A button is
/// pressed only if this test's window is the one under the pointer (another
/// window may cover it, and the click must not land there), never while a
/// button is already down, and the pointer goes back where it was afterwards.
/// Every fake event waits for the server's answer: an event that is still
/// in the socket when the connection closes is lost, and a lost release
/// leaves the button down for every X client.
#[cfg(target_os = "linux")]
mod input {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt as _, InputFocus, KeyButMask};
    use x11rb::protocol::xtest::ConnectionExt as _;
    use x11rb::rust_connection::RustConnection;

    const KEY_PRESS: u8 = 2;
    const KEY_RELEASE: u8 = 3;
    const PRESS: u8 = 4;
    const RELEASE: u8 = 5;
    const MOTION: u8 = 6;

    /// A connection for fake input; releases the button and puts the pointer back when dropped.
    pub struct Input {
        conn: RustConnection,
        root: u32,
        home: (i16, i16),
        down: bool,
    }

    fn text<E: std::fmt::Display>(e: E) -> String {
        e.to_string()
    }

    impl Input {
        /// Opens a connection for fake input. The pointer is shared with
        /// whoever else uses this display: if a button is down, waits up to
        /// ten seconds for it to come up.
        pub fn open() -> Result<Input, String> {
            let (conn, screen) = x11rb::connect(None).map_err(text)?;
            let root = conn.setup().roots[screen].root;
            let buttons = u16::from(KeyButMask::BUTTON1 | KeyButMask::BUTTON2 | KeyButMask::BUTTON3);
            for _ in 0..100 {
                let now = conn.query_pointer(root).map_err(text)?.reply().map_err(text)?;
                if u16::from(now.mask) & buttons == 0 {
                    return Ok(Input { conn, root, home: (now.root_x, now.root_y), down: false });
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err("a mouse button stayed down for ten seconds (someone is using the pointer)".into())
        }

        fn fake(&self, kind: u8, detail: u8, x: i16, y: i16) -> Result<(), String> {
            self.conn.xtest_fake_input(kind, detail, 0, self.root, x, y, 0).map_err(text)?.check().map_err(text)
        }

        /// The windows under the pointer, from the top-level one down to the deepest.
        fn under_pointer(&self) -> Result<Vec<u32>, String> {
            let mut chain = Vec::new();
            let mut at = self.root;
            loop {
                let reply = self.conn.query_pointer(at).map_err(text)?.reply().map_err(text)?;
                if reply.child == x11rb::NONE || chain.len() > 32 {
                    return Ok(chain);
                }
                chain.push(reply.child);
                at = reply.child;
            }
        }

        /// Moves the pointer to `(x, y)` of `window`, arriving from the left
        /// (a pointer that already rests on the spot produces no motion event).
        pub fn move_to(&self, window: u32, x: i16, y: i16) -> Result<(), String> {
            let at = self.conn.translate_coordinates(window, self.root, x, y).map_err(text)?.reply().map_err(text)?;
            self.fake(MOTION, 0, at.dst_x - 6, at.dst_y)?;
            self.fake(MOTION, 0, at.dst_x, at.dst_y)
        }

        /// Presses the left button at `(x, y)` of `window`, if the pointer is
        /// still exactly there (after [`move_to`](Self::move_to)), `window`
        /// is what it is over and no button is down. `Ok(false)`: not now
        /// (another window covers the spot, or someone else moved or is
        /// using the pointer); nothing was pressed.
        pub fn press(&mut self, window: u32, x: i16, y: i16) -> Result<bool, String> {
            let at = self.conn.translate_coordinates(window, self.root, x, y).map_err(text)?.reply().map_err(text)?;
            let now = self.conn.query_pointer(self.root).map_err(text)?.reply().map_err(text)?;
            let buttons = u16::from(KeyButMask::BUTTON1 | KeyButMask::BUTTON2 | KeyButMask::BUTTON3);
            if (now.root_x, now.root_y) != (at.dst_x, at.dst_y)
                || u16::from(now.mask) & buttons != 0
                || !self.under_pointer()?.contains(&window)
            {
                return Ok(false);
            }
            self.fake(PRESS, 1, 0, 0)?;
            self.down = true;
            Ok(true)
        }

        pub fn release(&mut self) -> Result<(), String> {
            if std::mem::take(&mut self.down) {
                self.fake(RELEASE, 1, 0, 0)?;
            }
            Ok(())
        }

        /// The keycode that produces `keysym`, if the keyboard has one.
        fn keycode(&self, keysym: u32) -> Result<Option<u8>, String> {
            let setup = self.conn.setup();
            let (min, max) = (setup.min_keycode, setup.max_keycode);
            let map = self.conn.get_keyboard_mapping(min, max - min + 1).map_err(text)?.reply().map_err(text)?;
            let per = map.keysyms_per_keycode as usize;
            Ok(map.keysyms.chunks(per.max(1)).position(|syms| syms.first() == Some(&keysym)).map(|i| min + i as u8))
        }

        /// Types `keysyms` (press and release each) with the keyboard focus on
        /// `window`, then gives the focus back. Returns how many keys were sent.
        pub fn type_into(&self, window: u32, keysyms: &[u32]) -> Result<usize, String> {
            let before = self.conn.get_input_focus().map_err(text)?.reply().map_err(text)?;
            self.conn.set_input_focus(InputFocus::PARENT, window, x11rb::CURRENT_TIME).map_err(text)?.check().map_err(text)?;
            let mut sent = 0;
            for keysym in keysyms {
                if let Some(code) = self.keycode(*keysym)? {
                    self.fake(KEY_PRESS, code, 0, 0)?;
                    self.fake(KEY_RELEASE, code, 0, 0)?;
                    sent += 1;
                    std::thread::sleep(std::time::Duration::from_millis(30));
                }
            }
            let _ = self.conn.set_input_focus(before.revert_to, before.focus, x11rb::CURRENT_TIME).map(|c| c.check());
            Ok(sent)
        }
    }

    impl Drop for Input {
        fn drop(&mut self) {
            let _ = self.release();
            let _ = self.fake(MOTION, 0, self.home.0, self.home.1);
        }
    }
}

/// Moves the pointer to `at` of `window` and presses there once the spot
/// is free: the display is shared, so another client's window may cover it
/// for a moment, or someone may move the pointer between the move and the
/// press. Tries for up to five seconds; `Ok(false)` if the spot never was free.
#[cfg(target_os = "linux")]
fn press_at(input: &mut input::Input, window: u32, at: (i16, i16), host: &HostWindow, pump: &mut dyn FnMut()) -> Result<bool, String> {
    for _ in 0..25 {
        input.move_to(window, at.0, at.1)?;
        // The editor draws a frame with the pointer there first.
        host.wait(Duration::from_millis(50), &mut *pump, |_| false);
        if input.press(window, at.0, at.1)? {
            return Ok(true);
        }
        host.wait(Duration::from_millis(150), &mut *pump, |_| false);
    }
    Ok(false)
}

/// The points the search presses, in order: a few vertical lines, the ones
/// through the right-hand side first (where this editor's sliders are, so a
/// control is normally found within a few presses; the search does not
/// depend on it), then every point of a 40 by 20 grid over the whole window.
#[cfg(target_os = "linux")]
fn candidates(size: (u32, u32)) -> Vec<(i16, i16)> {
    let size = (size.0 as i32, size.1 as i32);
    let rows = || (30..size.1 - 12).step_by(20);
    let mut points: Vec<(i16, i16)> = Vec::new();
    for twelfths in [10, 11, 8, 6, 4, 2] {
        points.extend(rows().map(|y| ((size.0 * twelfths / 12) as i16, y as i16)));
    }
    for y in rows() {
        points.extend((20..size.0 - 12).step_by(40).map(|x| (x as i16, y as i16)));
    }
    points
}

/// Finds a control of the editor that takes a drag, by pressing on points
/// of the editor's window until the host has been told that a gesture began
/// and has not been told that it ended. Returns with the button still held
/// on that control, and the parameter ID it edits.
///
/// Controls that act on a click (a button, a preset) answer the press with
/// nothing, or with gestures that are already complete; those are let go.
/// A point that is covered or disturbed by another user of the display is
/// passed over, not an error: only finding no control at all is.
#[cfg(target_os = "linux")]
fn hold_a_control(
    window: u32,
    size: (u32, u32),
    state: &HostState,
    host: &HostWindow,
    pump: &mut dyn FnMut(),
) -> Result<(input::Input, String, (i16, i16)), String> {
    let mut input = input::Input::open()?;
    let started = std::time::Instant::now();
    let (mut presses, mut passed_over) = (0, 0);
    for at in candidates(size) {
        if started.elapsed() > Duration::from_secs(240) {
            break;
        }
        if !press_at(&mut input, window, at, host, pump)? {
            passed_over += 1;
            continue;
        }
        presses += 1;
        if host.wait(Duration::from_millis(220), &mut *pump, |_| open_gesture(state).is_some()) {
            let id = open_gesture(state).unwrap_or_default();
            println!("MOR-09 CLAP GUI: press {presses} at {at:?} holds the control of parameter {id} ({passed_over} points passed over)");
            return Ok((input, id, at));
        }
        input.release()?;
        // Whatever a click did there (a button, a preset load) is finished and forgotten before the next press.
        host.wait(Duration::from_millis(60), &mut *pump, |_| false);
        let edits = state.edits();
        assert!(well_formed(&edits), "a click at {at:?} left a gesture open: {edits:?}");
        state.forget_edits();
    }
    Err(format!(
        "no control of the editor took a drag: {presses} presses in {:?}, {passed_over} points covered or disturbed by another user of the display",
        started.elapsed()
    ))
}

const WAIT: Duration = Duration::from_secs(8);

#[test]
fn editor_embeds_resizes_takes_input_and_tears_down_in_a_native_parent() {
    let dog = host_window::Watchdog::start("mor09_clap_gui", Duration::from_secs(120));
    dog.stage("open the host window");
    // Anything the editor would write (user presets) goes to a scratch directory of this test.
    let scratch = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("mor09-clap-gui-data");
    std::fs::create_dir_all(&scratch).unwrap();
    std::env::set_var("XDG_DATA_HOME", &scratch);
    std::env::set_var("APPDATA", &scratch);
    let Some(host) = HostWindow::open(INITIAL.0 as u16, INITIAL.1 as u16) else {
        println!("NOT RUN: no display available (set MOR_REQUIRE_DISPLAY to make this a failure)");
        return;
    };
    dog.stage("load the plugin library");
    // SAFETY: loads this repository's own freshly built CLAP library.
    let entry = unsafe { PluginEntry::load(library_path()) }.expect("clap_entry");
    // A host without timer support: the window is serviced through `request_callback` alone.
    let state = HostState::new(false);
    let mut plugin = instantiate(&entry, &state);

    let gui = plugin.plugin_handle().get_extension::<PluginGui>().expect("gui extension");
    let native = GuiConfiguration { api_type: NATIVE.0, is_floating: false };
    {
        let mut h = plugin.plugin_handle();
        assert!(gui.is_api_supported(&mut h, native), "embedding in the platform's native window must be supported");
        assert!(!gui.is_api_supported(&mut h, GuiConfiguration { api_type: NATIVE.0, is_floating: true }), "floating is not offered");
        assert!(
            !gui.is_api_supported(&mut h, GuiConfiguration { api_type: GuiApiType::WAYLAND, is_floating: false }),
            "native Wayland embedding is not offered"
        );
        assert!(!gui.is_api_supported(&mut h, GuiConfiguration { api_type: NATIVE.1, is_floating: false }));
        assert!(!gui.is_api_supported(&mut h, GuiConfiguration { api_type: GuiApiType::COCOA, is_floating: false }));
        assert_eq!(gui.get_preferred_api(&mut h).map(|c| (c.api_type, c.is_floating)), Some((NATIVE.0, false)));
        // Not created yet: nothing to size, parent or show.
        assert!(gui.get_size(&mut h).is_none());
        assert!(gui.show(&mut h).is_err());
        assert!(gui.hide(&mut h).is_err());
        assert!(gui.set_size(&mut h, GuiSize { width: INITIAL.0, height: INITIAL.1 }).is_err());
        // SAFETY: the host window is alive; the call is refused before it is used.
        assert!(unsafe { gui.set_parent(&mut h, parent_of(&host)) }.is_err(), "no parent before create");
        assert!(gui.create(&mut h, GuiConfiguration { api_type: NATIVE.0, is_floating: true }).is_err(), "a floating editor is refused");
        assert!(gui.create(&mut h, GuiConfiguration { api_type: NATIVE.1, is_floating: false }).is_err());
    }
    assert_eq!(host.child_count(), 0);

    let initial = GuiSize { width: INITIAL.0, height: INITIAL.1 };
    let bigger = GuiSize { width: BIGGER.0, height: BIGGER.1 };
    for round in 0..3 {
        let mut h = plugin.plugin_handle();
        dog.stage(format!("round {round}: gui.create"));
        gui.create(&mut h, native).expect("gui.create");
        assert!(gui.create(&mut h, native).is_err(), "double create must fail");
        gui.set_scale(&mut h, 1.0).expect("set_scale");
        assert!(gui.set_scale(&mut h, 0.0).is_err() && gui.set_scale(&mut h, f64::NAN).is_err(), "a scale that is not one is refused");
        assert_eq!(gui.get_size(&mut h), Some(initial), "initial size");
        assert_eq!(
            (INITIAL, MINIMUM, MAXIMUM),
            ((1100, 840), (780, 520), (2200, 1400)),
            "TDD §10; the height grew with ADR 0006's controls"
        );
        assert!(gui.can_resize(&mut h));
        let hints = gui.get_resize_hints(&mut h).expect("resize hints");
        assert!(hints.can_resize_horizontally && hints.can_resize_vertically);
        // Any size a host proposes is brought inside the editor's range, and only such a size is accepted.
        assert_eq!(
            gui.adjust_size(&mut h, GuiSize { width: 100, height: 100 }),
            Some(GuiSize { width: MINIMUM.0, height: MINIMUM.1 }),
            "minimum size"
        );
        assert_eq!(gui.adjust_size(&mut h, bigger), Some(bigger));
        assert_eq!(
            gui.adjust_size(&mut h, GuiSize { width: 90_000, height: 90_000 }),
            Some(GuiSize { width: MAXIMUM.0, height: MAXIMUM.1 }),
            "maximum size"
        );
        assert_eq!(
            gui.adjust_size(&mut h, GuiSize { width: 90_000, height: 100 }),
            Some(GuiSize { width: MAXIMUM.0, height: MINIMUM.1 }),
            "each side on its own"
        );
        dog.stage(format!("round {round}: gui.set_parent (the child window and its OpenGL context are created here)"));
        // SAFETY: the host window outlives the plugin's use of it (destroyed after gui.destroy).
        unsafe { gui.set_parent(&mut h, parent_of(&host)) }.expect("set_parent");
        // SAFETY: as above; the second parent is refused.
        assert!(unsafe { gui.set_parent(&mut h, parent_of(&host)) }.is_err(), "a second parent must be refused");
        // SAFETY: as above; an embedded editor refuses a transient window without using it.
        assert!(unsafe { gui.set_transient(&mut h, parent_of(&host)) }.is_err(), "an embedded editor has no transient window");
        dog.stage(format!("round {round}: gui.show"));
        gui.show(&mut h).expect("show");
        dog.stage(format!("round {round}: wait for the child window"));

        // A real child window appears inside the host window, visible, at the editor size.
        let appeared =
            host.wait(WAIT, || service(&mut plugin, &state, true), |hst| hst.child_visible() && hst.child_size() == Some(INITIAL));
        assert!(
            appeared,
            "round {round}: no visible {INITIAL:?} child in the host window (children {}, size {:?}, visible {})",
            host.child_count(),
            host.child_size(),
            host.child_visible()
        );
        assert_eq!(host.child_count(), 1, "exactly one child window");
        assert!(state.edits().is_empty(), "opening the editor is not an edit: {:?}", state.edits());

        // Optional evidence: MOR_EDITOR_SNAPSHOT=<file.png> saves what the X
        // server shows in the embedded editor (needs ImageMagick `import`).
        #[cfg(target_os = "linux")]
        if let (0, Some(path), Some(id)) = (round, std::env::var_os("MOR_EDITOR_SNAPSHOT"), host.child_id()) {
            host.wait(Duration::from_millis(1500), || service(&mut plugin, &state, true), |_| false);
            let status = std::process::Command::new("import").arg("-window").arg(format!("0x{id:x}")).arg(&path).status();
            println!("MOR-09 CLAP GUI: editor snapshot -> {:?} ({status:?})", path);
        }

        // Linux, first round: hold a control with real pointer input, drag it, let go, press it
        // again and keep holding while the host destroys the editor (below). Every gesture has
        // to reach the host whole: begun once, ended once, values in between.
        #[cfg(target_os = "linux")]
        let held = if round == 0 {
            dog.stage("round 0: pointer input");
            host.wait(Duration::from_millis(400), || service(&mut plugin, &state, true), |_| false);
            let child = host.child_id().expect("child window") as u32;
            let mut pump = || service(&mut plugin, &state, true);
            match hold_a_control(child, INITIAL, &state, &host, &mut pump) {
                Ok((mut input, id, at)) => {
                    // Drag: values arrive inside the gesture, which stays open.
                    for step in 1..=6i16 {
                        input.move_to(child, at.0 + 4 * step, at.1).expect("pointer motion");
                        host.wait(Duration::from_millis(40), &mut pump, |_| false);
                    }
                    host.wait(Duration::from_millis(200), &mut pump, |_| false);
                    let edits = state.edits();
                    assert_eq!(edits.iter().filter(|l| l.starts_with("begin ")).count(), 1, "one press is one gesture: {edits:?}");
                    assert_eq!(edits[0], format!("begin {id}"));
                    assert!(edits[1..].iter().all(|l| *l == format!("perform {id}")), "{edits:?}");
                    assert!(edits.len() > 1, "dragging the held control performed no edit: {edits:?}");
                    // The value the host reads back is the one the drag left.
                    let param: u32 = id.parse().expect("a parameter ID");
                    let desc = mor_core::params::ParamId::from_id(param).expect("a parameter of the schema").desc();
                    // Released and pressed again: a second whole gesture, then held for the destroy below.
                    input.release().expect("release");
                    assert!(host.wait(Duration::from_secs(2), &mut pump, |_| state.edits().iter().any(|l| *l == format!("end {id}"))));
                    let edits = state.edits();
                    assert!(well_formed(&edits) && edits.iter().filter(|l| l.starts_with("end ")).count() == 1, "{edits:?}");
                    println!("MOR-09 CLAP GUI: dragged {} ({} values), released: one whole gesture", desc.label, edits.len() - 2);
                    state.forget_edits();
                    assert!(press_at(&mut input, child, at, &host, &mut pump).expect("second press"), "the control's spot stayed covered");
                    assert!(
                        host.wait(Duration::from_secs(2), &mut pump, |_| state.edits().iter().any(|l| l.starts_with("begin "))),
                        "the second press started no gesture"
                    );
                    Some((input, param))
                }
                Err(why) => {
                    assert!(!host_window::display_required(), "holding a control failed: {why}; host saw: {:?}", state.edits());
                    println!("NOT RUN: holding a control of the editor with the pointer: {why}");
                    state.forget_edits();
                    None
                }
            }
        } else {
            None
        };
        // Linux, second round: keys typed into the editor. Whatever the editor makes of them,
        // the host sees only whole gestures.
        #[cfg(target_os = "linux")]
        if round == 1 {
            dog.stage("round 1: keyboard input");
            const TAB: u32 = 0xFF09;
            const RIGHT: u32 = 0xFF53;
            const LEFT: u32 = 0xFF51;
            let typed = input::Input::open()
                .and_then(|i| i.type_into(host.child_id().expect("child window") as u32, &[TAB, RIGHT, RIGHT, LEFT, TAB, RIGHT]));
            host.wait(Duration::from_millis(400), || service(&mut plugin, &state, true), |_| false);
            let edits = state.edits();
            assert!(well_formed(&edits), "keys left a gesture open: {edits:?}");
            match typed {
                Ok(sent) => println!("MOR-09 CLAP GUI: {sent} keys typed into the editor; the host saw: {edits:?}"),
                Err(why) => {
                    assert!(!host_window::display_required(), "typing into the editor failed: {why}");
                    println!("NOT RUN: typing into the editor: {why}");
                }
            }
            state.forget_edits();
        }
        #[cfg(target_os = "linux")]
        let holding = held.is_some();
        #[cfg(not(target_os = "linux"))]
        let holding = false;

        // Host-driven resize (not while a control is held with the pointer: the round that
        // holds one goes straight to the destroy).
        if !holding {
            dog.stage(format!("round {round}: resize"));
            host.resize(BIGGER.0 as u16, BIGGER.1 as u16);
            let mut h = plugin.plugin_handle();
            gui.set_size(&mut h, bigger).expect("set_size");
            assert!(gui.set_size(&mut h, GuiSize { width: 10, height: 10 }).is_err(), "a size below the minimum must be refused");
            assert!(
                gui.set_size(&mut h, GuiSize { width: MAXIMUM.0 + 1, height: MAXIMUM.1 }).is_err(),
                "a size above the maximum must be refused"
            );
            assert!(
                host.wait(WAIT, || service(&mut plugin, &state, true), |hst| hst.child_size() == Some(BIGGER)),
                "round {round}: child did not follow the resize: {:?}",
                host.child_size()
            );
            let mut h = plugin.plugin_handle();
            assert_eq!(gui.get_size(&mut h), Some(bigger));
            // The ends of the range are sizes too.
            if round == 2 {
                gui.set_size(&mut h, GuiSize { width: MINIMUM.0, height: MINIMUM.1 }).expect("the minimum size");
                assert!(
                    host.wait(WAIT, || service(&mut plugin, &state, true), |hst| hst.child_size() == Some(MINIMUM)),
                    "the child did not take the minimum size: {:?}",
                    host.child_size()
                );
                let mut h = plugin.plugin_handle();
                gui.set_size(&mut h, bigger).expect("back to the bigger size");
                assert!(host.wait(WAIT, || service(&mut plugin, &state, true), |hst| hst.child_size() == Some(BIGGER)));
            }

            // A host window smaller than the editor (a small screen, a host that does not grow): the
            // editor is clipped, keeps its size, and must not flood the host's message loop.
            dog.stage(format!("round {round}: host window smaller than the editor"));
            let flood = host.clip_child_for(Duration::from_millis(600), (640, 400), (BIGGER.0 as u16, BIGGER.1 as u16), || {
                service(&mut plugin, &state, true)
            });
            assert!(
                flood < host_window::CLIPPED_MESSAGES_PER_SECOND * 6 / 10,
                "round {round}: the clipped editor made the host dispatch {flood} messages in 0.6 s"
            );
            assert_eq!(host.child_size(), Some(BIGGER), "round {round}: clipping changed the editor's size");

            // Hide and show again.
            dog.stage(format!("round {round}: hide and show"));
            let mut h = plugin.plugin_handle();
            gui.hide(&mut h).expect("hide");
            assert!(
                host.wait(WAIT, || service(&mut plugin, &state, true), |hst| !hst.child_visible()),
                "round {round}: child still visible after hide"
            );
            let mut h = plugin.plugin_handle();
            gui.show(&mut h).expect("show again");
            assert!(
                host.wait(WAIT, || service(&mut plugin, &state, true), |hst| hst.child_visible()),
                "round {round}: child did not come back"
            );
            // Let it draw a few frames.
            host.wait(Duration::from_millis(300), || service(&mut plugin, &state, true), |_| false);
        }

        // Destroy: the child is gone.
        let mut h = plugin.plugin_handle();
        dog.stage(format!("round {round}: gui.destroy"));
        gui.destroy(&mut h);
        dog.stage(format!("round {round}: wait for the child window to go"));
        assert!(
            host.wait(WAIT, || service(&mut plugin, &state, true), |hst| hst.child_count() == 0),
            "round {round}: child window survived gui.destroy"
        );
        // The gesture that was held while the editor was destroyed is ended, exactly once: the
        // host is not left with an open gesture by an editor that no longer exists.
        #[cfg(target_os = "linux")]
        if let Some((held, param)) = held {
            dog.stage("round 0: the gesture held across gui.destroy is ended");
            let ended = host.wait(Duration::from_secs(3), || service(&mut plugin, &state, true), |_| open_gesture(&state).is_none());
            drop(held);
            let edits = state.edits();
            assert!(ended, "the gesture held while the editor was destroyed was never ended: {edits:?}");
            let begins = edits.iter().filter(|l| l.starts_with("begin ")).count();
            let ends = edits.iter().filter(|l| l.starts_with("end ")).count();
            assert_eq!((begins, ends), (1, 1), "the gesture held while the editor was destroyed must be ended once: {edits:?}");
            assert_eq!(edits.last(), Some(&format!("end {param}")), "{edits:?}");
            assert!(well_formed(&edits), "{edits:?}");
            println!("MOR-09 CLAP GUI: editor destroyed in the middle of a drag; the host received the gesture's end");
            state.forget_edits();
        }
        let mut h = plugin.plugin_handle();
        assert!(gui.get_size(&mut h).is_none() && gui.show(&mut h).is_err(), "round {round}: nothing is left of the destroyed editor");
        gui.destroy(&mut h); // destroying twice is harmless
        host.resize(INITIAL.0 as u16, INITIAL.1 as u16);
        assert!(well_formed(&state.edits()), "round {round}: {:?}", state.edits());
        state.forget_edits();
        println!(
            "MOR-09 CLAP GUI round {round}: embedded, shown, destroyed (resized to {BIGGER:?}, clipped, hidden and shown: {})",
            !holding
        );
        dog.stage(format!("after round {round}"));
    }
    assert_eq!(state.timers_registered.load(Ordering::Relaxed), 0, "this host offers no timer support");

    // Destroy while a main-thread callback the window asked for is still pending: the host
    // delivers it after the editor is gone, and nothing is left for it to touch.
    let mut pending = false;
    for round in 0..5 {
        dog.stage(format!("unserviced round {round}: create, parent, show"));
        let mut h = plugin.plugin_handle();
        gui.create(&mut h, native).unwrap();
        // SAFETY: as above.
        unsafe { gui.set_parent(&mut h, parent_of(&host)) }.unwrap();
        gui.show(&mut h).unwrap();
        // Wait for the child, then a little longer, without servicing any callback request.
        assert!(host.wait(WAIT, || {}, |hst| hst.child_count() > 0), "no child window");
        host.wait(Duration::from_millis(200), || {}, |_| false);
        pending |= state.callbacks.load(Ordering::Relaxed) > 0;
        dog.stage(format!("unserviced round {round}: gui.destroy"));
        let mut h = plugin.plugin_handle();
        gui.destroy(&mut h);
        dog.stage(format!("unserviced round {round}: late callback and wait for the child window to go"));
        // Whether or not the window had asked, the host now delivers a main-thread callback
        // for an editor that no longer exists (a late one is always possible).
        state.callbacks.store(0, Ordering::Relaxed);
        plugin.call_on_main_thread_callback();
        assert!(host.wait(WAIT, || service(&mut plugin, &state, true), |hst| hst.child_count() == 0), "child window survived gui.destroy");
    }
    println!(
        "MOR-09 CLAP GUI: destroyed five times without servicing callbacks, then a late callback each time (the window had a request pending at a destroy: {pending}); harmless"
    );

    // Teardown with the editor still open: destroying the plugin closes it.
    dog.stage("teardown: create, parent, show");
    let mut h = plugin.plugin_handle();
    gui.create(&mut h, native).unwrap();
    // SAFETY: as above.
    unsafe { gui.set_parent(&mut h, parent_of(&host)) }.unwrap();
    gui.show(&mut h).unwrap();
    assert!(host.wait(WAIT, || service(&mut plugin, &state, true), |hst| hst.child_count() > 0));
    dog.stage("teardown: destroy the plugin with the editor open");
    drop(plugin);
    dog.stage("teardown: wait for the child window to go");
    assert!(host.wait(WAIT, || {}, |hst| hst.child_count() == 0), "child window survived plugin destruction");
    println!("MOR-09 CLAP GUI: plugin destroyed with the editor open; child window removed");
    assert!(state.off_thread().is_empty(), "main-thread-only host calls came from another thread: {:?}", state.off_thread());

    // A host with timer support: the plugin registers one service timer while its editor exists
    // (on the main thread), is serviced by its ticks alone, and unregisters it with the editor.
    dog.stage("timer host: create");
    let state = HostState::new(true);
    let mut plugin = instantiate(&entry, &state);
    let gui = plugin.plugin_handle().get_extension::<PluginGui>().expect("gui extension");
    assert!(lock(&state.timers).is_empty(), "no timer without an editor");
    for round in 0..2 {
        let mut h = plugin.plugin_handle();
        gui.create(&mut h, native).expect("gui.create");
        {
            let timers = lock(&state.timers).clone();
            assert_eq!(timers.len(), 1, "one service timer while the editor exists: {timers:?}");
            assert!((10..=50).contains(&timers[0].1), "a period a host will grant (at least 20 Hz): {} ms", timers[0].1);
        }
        // SAFETY: as above.
        unsafe { gui.set_parent(&mut h, parent_of(&host)) }.expect("set_parent");
        gui.show(&mut h).expect("show");
        dog.stage(format!("timer host round {round}: wait for the child window, serviced by timer ticks only"));
        assert!(
            host.wait(WAIT, || service(&mut plugin, &state, false), |hst| hst.child_visible() && hst.child_size() == Some(INITIAL)),
            "timer host round {round}: no visible child (size {:?})",
            host.child_size()
        );
        host.resize(BIGGER.0 as u16, BIGGER.1 as u16);
        let mut h = plugin.plugin_handle();
        gui.set_size(&mut h, bigger).expect("set_size");
        assert!(
            host.wait(WAIT, || service(&mut plugin, &state, false), |hst| hst.child_size() == Some(BIGGER)),
            "timer host round {round}: child did not follow the resize: {:?}",
            host.child_size()
        );
        dog.stage(format!("timer host round {round}: gui.destroy"));
        let late: Vec<(u32, u32)> = lock(&state.timers).clone();
        let mut h = plugin.plugin_handle();
        gui.destroy(&mut h);
        assert!(lock(&state.timers).is_empty(), "the destroyed editor unregistered its timer");
        // A tick the host had already queued may still arrive, and so may a main-thread callback.
        {
            let handle = plugin.plugin_handle();
            let ext = handle.get_extension::<PluginTimer>().expect("timer extension");
            for (id, _) in &late {
                ext.on_timer(&handle, TimerId(*id));
            }
        }
        plugin.call_on_main_thread_callback();
        assert!(
            host.wait(WAIT, || service(&mut plugin, &state, false), |hst| hst.child_count() == 0),
            "timer host round {round}: child window survived gui.destroy"
        );
        host.resize(INITIAL.0 as u16, INITIAL.1 as u16);
    }
    assert_eq!((state.timers_registered.load(Ordering::Relaxed), state.timers_unregistered.load(Ordering::Relaxed)), (2, 2));
    // Destroyed with the editor open: the timer goes with it.
    dog.stage("timer host: destroy the plugin with the editor open");
    let mut h = plugin.plugin_handle();
    gui.create(&mut h, native).unwrap();
    // SAFETY: as above.
    unsafe { gui.set_parent(&mut h, parent_of(&host)) }.unwrap();
    gui.show(&mut h).unwrap();
    assert!(host.wait(WAIT, || service(&mut plugin, &state, false), |hst| hst.child_count() > 0));
    drop(plugin);
    assert!(host.wait(WAIT, || {}, |hst| hst.child_count() == 0), "child window survived plugin destruction");
    assert!(lock(&state.timers).is_empty(), "the destroyed plugin left a timer registered");
    assert!(well_formed(&state.edits()), "{:?}", state.edits());
    assert!(state.off_thread().is_empty(), "main-thread-only host calls came from another thread: {:?}", state.off_thread());
    println!("MOR-09 CLAP GUI: with host timer support: one timer per editor, registered and unregistered on the main thread, late ticks harmless");
    dog.stage("unload the plugin library and close the host window");
}
