//! Kawaro interface: the hexagonal hive popup and the settings window
//! ([`SettingsWindow`], docs/adr/0002-settings-components.md). Contract in
//! docs/architecture.md ("UI contract"); spike results in
//! docs/adr/0001-ui-toolkit.md.
//!
//! Rendering is Slint with the software renderer on winit. Colours, sizes and
//! durations come from `design/tokens.json` through `build.rs`; the font is
//! IBM Plex Sans Arabic, embedded from `crates/ui/fonts/` (SIL OFL 1.1).
//!
//! Environment overrides read once in [`Hive::new`]:
//! - `KAWARO_COLOR_SCHEME=light|dark` forces the theme (otherwise the
//!   system colour scheme, through Slint's `Palette.color-scheme`).
//! - `KAWARO_REDUCED_MOTION=1|0` forces reduced motion on or off (otherwise
//!   KDE or GNOME settings, see the `motion` module).
//! - `KAWARO_GLASS=1|0` forces the glass surfaces on or off (S-017; the
//!   compositor blur detection of S-017d drives [`Hive::set_glass`]).

// Windows has no drop receiver or preview yet, so some items are unused there.
#![cfg_attr(not(unix), allow(dead_code))]

// Some events (Cancel, Escape, ClickOutside) are only fed by its tests so far.
#[cfg(target_os = "linux")]
mod a11y;
#[cfg_attr(not(test), allow(dead_code))]
pub mod dnd;
// The pure drop tracker (S-047); only the Windows glue drives it.
#[cfg_attr(not(windows), allow(dead_code))]
mod drop_track;
mod geometry;
mod icons;
#[cfg(target_os = "linux")]
mod layer;
#[cfg(target_os = "linux")]
mod layer_keyboard;
#[cfg(target_os = "linux")]
#[doc(hidden)]
pub use layer::after_catcher_ready;
pub mod layout;
mod motion;
// Only the Windows window picks a monitor; the tests run everywhere.
pub mod film;
#[cfg_attr(not(windows), allow(dead_code))]
mod monitor;
pub mod overlay;
#[cfg(target_os = "linux")]
mod platform;
mod preview;
// Preview worker (S-118): header probe, bounded draft decode, hexagon mask
// and the newest-wins generation machine. Nothing starts until S-119 asks
// after the first hive frame.
pub mod preview_worker;
// The production preview scheduler (S-142): one worker, one provider, one
// running request and one pending request for every panel of the hive.
pub mod preview_schedule;
// S-119 stage 2: the option panel model and its preview. The slint types it
// fills (StageOption, StagePreset, StageKind) are generated from hive.slint.
#[cfg(target_os = "linux")]
mod receiver;
/// S-149: the pointer a hive opened at and the root size it was placed on.
type Placement = ((f32, f32), (u32, u32));

pub mod results_view;
pub mod saved_presets;
pub mod session;
mod settings;
mod shell;
pub mod stage_two;
#[cfg(unix)]
pub mod thumb;
pub mod welcome;
#[cfg(windows)]
mod win_window;
#[cfg(target_os = "linux")]
mod x11;
#[cfg(target_os = "linux")]
mod x11_pointer;
mod tokens {
    include!(concat!(env!("OUT_DIR"), "/tokens.rs"));
}

pub use drop_track::{Source, drop_hive_allowed};
pub use icons::icon_names;
pub use kawaro_core::i18n::Lang;
pub use settings::SettingsWindow;
pub use shell::{Rect, privacy_statement, reset_page_memory};
mod updates;
pub use updates::{UpdateResult, UpdateState, about_line, state_from_status};

use kawaro_core::config::DropMode;
use kawaro_core::image_preview::SharedPreviewProvider;
use layout::{Nav, Plan};
use preview_schedule::Scheduler;
use slint::winit_030::{CustomApplicationHandler, EventResult, winit};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

slint::include_modules!();

/// One action in the hive. `code` is the short text drawn in the cell
/// (WEBP, PDF), `label` the full name shown in the centre on hover and read by
/// screen readers. `icon` names one of the built-in icons ([`icon_names`]),
/// drawn above the code; empty or unknown shows the code alone. `ring` is 1
/// for common actions, 2 for the rest. A cell with `enabled` false (a skipped
/// file, S-108) never chooses; a non empty `reason` replaces the label in the
/// centre while the cell is highlighted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HiveCell {
    pub id: String,
    pub code: String,
    pub label: String,
    pub icon: String,
    pub ring: u8,
    pub enabled: bool,
    pub reason: String,
    /// S-119: the action declares `[action.options]`, so the hive shows the
    /// Customize pill when this cell is highlighted and Shift+Enter opens the
    /// stage 2 panel.
    pub customize: bool,
}

/// Activation token for the next window adapter, consumed by the winit
/// attributes hook. Slint runs the hook only when a component creates its
/// window adapter, not when it recreates the winit window on `show()` after a
/// `hide()` (those attributes are rebuilt without the hook). So `present`
/// builds a fresh hive component whenever it has a token (S-013).
static PENDING_TOKEN: Mutex<Option<String>> = Mutex::new(None);

/// Puts an activation token in the slot the next window adapter consumes
/// (S-131). The caller clears it after the build, so it never leaks into
/// another window.
pub fn set_pending_token(token: Option<String>) {
    if let Ok(mut slot) = PENDING_TOKEN.lock() {
        *slot = token;
    }
}

/// Clears the pending activation token after a build (S-131).
pub fn clear_pending_token() {
    if let Ok(mut slot) = PENDING_TOKEN.lock() {
        slot.take();
    }
}

thread_local! {
    /// The hive window had keyboard focus since the last `present`.
    static WAS_FOCUSED: Cell<bool> = const { Cell::new(false) };
    /// Called when focus goes away after having been there.
    static ON_FOCUS_LOST: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
    /// Address of the hive's `slint::Window`, so focus events of other
    /// windows (the settings window) never close the hive. 0 until a hive exists.
    static HIVE_WINDOW: Cell<usize> = const { Cell::new(0) };
    /// Runs once right after the next frame is drawn (measurement hook).
    static AFTER_FRAME: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
    /// A drop-mode show waits for its new surface to bind the drop receiver.
    static ATTACH_PENDING: Cell<bool> = const { Cell::new(false) };
    /// The hive that gets the drop receiver's notes (the current one, since
    /// a language or theme change builds a new hive).
    static DROP_HIVE: RefCell<Weak<Inner>> = const { RefCell::new(Weak::new()) };
    /// The window path still owes this show's `hive surface` line, for a
    /// window of this logical size (S-018 AC11).
    static WINDOW_REPORT: Cell<Option<(f32, f32)>> = const { Cell::new(None) };
    /// The X11 hive's planned position, until its line is printed (S-116).
    #[cfg(target_os = "linux")]
    static X11_PLACE: RefCell<Option<x11::PlaceCheck>> = const { RefCell::new(None) };
    /// This X11 show still owes its always on top request (S-115): winit
    /// sends it at creation, before the window is mapped, and a window
    /// manager ignores `_NET_WM_STATE` messages for an unmapped window.
    #[cfg(target_os = "linux")]
    static X11_TOP: Cell<bool> = const { Cell::new(false) };
    /// The hive of the last show, which the layer path lays out again at
    /// the pointer (S-019c, S-019d).
    static SHOWN: RefCell<Weak<Inner>> = const { RefCell::new(Weak::new()) };
}

/// Lays out the shown hive with `plan` (the layer path's plan at the
/// pointer), keeping its texts and preview.
#[cfg(target_os = "linux")]
fn set_shown_plan(plan: Plan) {
    if let Some(inner) = SHOWN.with(|h| h.borrow().upgrade()) {
        inner.set_plan(plan);
    }
}

/// S-149: the cells of the shown page for a hive placed at `anchor` on a
/// `screen` sized output. The layer path asks for them once its placement
/// is known, so the page fits the slots the screen accepts.
#[cfg(target_os = "linux")]
pub(crate) fn page_cells_at(
    anchor: Option<(f32, f32)>,
    screen: (u32, u32),
) -> Option<Vec<HiveCell>> {
    let inner = SHOWN.with(|h| h.borrow().upgrade())?;
    inner.page_cells_at(anchor, screen)
}

/// Prints `hive surface: KIND X Y W H` in logical screen pixels when
/// `KAWARO_DEBUG_FOCUS` is set (S-018 AC11).
fn report_surface(kind: &str, x: i32, y: i32, w: u32, h: u32) {
    if std::env::var_os("KAWARO_DEBUG_FOCUS").is_some() {
        stderr_line(&format!("hive surface: {kind} {x} {y} {w} {h}"));
    }
}

/// The window path's line, on a redraw once the window has the hive's size.
/// No Wayland client knows its own position, so X Y assume the compositor
/// centres the window on its output, as GNOME and KWin do.
fn report_window(w: &winit::window::Window) {
    let Some((ew, eh)) = WINDOW_REPORT.with(Cell::get) else {
        return;
    };
    let size = w.inner_size().to_logical::<f64>(w.scale_factor());
    if (size.width - f64::from(ew)).abs() > 1.0 || (size.height - f64::from(eh)).abs() > 1.0 {
        return;
    }
    #[cfg(target_os = "linux")]
    if let Some(step) = x11_place_step(w, false) {
        if let x11::PlaceStep::Report((x, y)) = step {
            WINDOW_REPORT.with(|c| c.set(None));
            X11_PLACE.with(|p| p.borrow_mut().take());
            stderr_report_x11(x, y, size);
        }
        return;
    }
    WINDOW_REPORT.with(|c| c.set(None));
    let (mx, my, mw, mh) = w
        .current_monitor()
        .or_else(|| w.available_monitors().next())
        .map(|m| {
            let s = m.scale_factor();
            let p = m.position().to_logical::<f64>(s);
            let z = m.size().to_logical::<f64>(s);
            (p.x, p.y, z.width, z.height)
        })
        .unwrap_or((0.0, 0.0, size.width, size.height));
    let centre = |o: f64, m: f64, s: f64| (o + ((m - s) / 2.0).max(0.0)).round() as i32;
    report_surface(
        "window",
        centre(mx, mw, size.width),
        centre(my, mh, size.height),
        size.width.round() as u32,
        size.height.round() as u32,
    );
}

/// The next step of the X11 hive's placement for the real window `w`, or
/// `None` when this show is not on X11. Asks for the planned position
/// (`set_outer_position`, after the window is mapped) when the window
/// manager placed it elsewhere (S-116).
#[cfg(target_os = "linux")]
fn x11_place_step(w: &winit::window::Window, moved: bool) -> Option<x11::PlaceStep> {
    X11_PLACE.with(|p| {
        let mut p = p.borrow_mut();
        let check = p.as_mut()?;
        let at = w.outer_position().ok().map(|a| (a.x, a.y))?;
        let step = if moved {
            check.moved(at)
        } else {
            check.seen(at)
        };
        if let x11::PlaceStep::Move((x, y)) = step {
            w.set_outer_position(winit::dpi::PhysicalPosition::new(x, y));
        }
        Some(step)
    })
}

/// Prints the X11 surface line for a window of logical `size`.
#[cfg(target_os = "linux")]
fn stderr_report_x11(x: i32, y: i32, size: winit::dpi::LogicalSize<f64>) {
    if std::env::var_os("KAWARO_DEBUG_FOCUS").is_some() {
        stderr_line(&x11::surface_line(
            x,
            y,
            size.width.round() as u32,
            size.height.round() as u32,
        ));
    }
}

/// The last pointer position the shown layer catcher saw, in global logical
/// coordinates (S-104): where a re-show of a held key leaves its hole.
pub fn last_pointer() -> Option<(f64, f64)> {
    #[cfg(target_os = "linux")]
    {
        layer::last_pointer()
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Prints `line` and its newline to stderr in one write, so the libwayland
/// trace (`WAYLAND_DEBUG`) printed on the same stderr from another thread
/// cannot land inside a line the test scripts read.
pub fn stderr_line(line: &str) {
    use std::io::Write;
    let _ = std::io::stderr().write_all(format!("{line}\n").as_bytes());
}

/// Prints `hive preview: WHAT` when `KAWARO_DEBUG_FOCUS` is set: the
/// thumbnail size handed to Slint, or the kind icon (S-018 AC27).
#[cfg(unix)]
fn debug_preview(what: &str) {
    if std::env::var_os("KAWARO_DEBUG_FOCUS").is_some() {
        stderr_line(&format!("hive preview: {what}"));
    }
}

fn window_key(w: &slint::Window) -> usize {
    w as *const slint::Window as usize
}

/// True when the event comes from the hive window. Events without a Slint
/// window, or before a hive exists, count as the hive's (single-window case).
fn is_hive_window(w: Option<&slint::Window>) -> bool {
    let hive = HIVE_WINDOW.with(Cell::get);
    match w {
        Some(w) if hive != 0 => window_key(w) == hive,
        _ => true,
    }
}

/// Focus bookkeeping shared by the winit handler and the tests.
fn focus_changed(focused: bool) {
    if focused {
        WAS_FOCUSED.with(|c| c.set(true));
    } else if WAS_FOCUSED.with(|c| c.replace(false)) {
        let handler = ON_FOCUS_LOST.with(|h| h.borrow().clone());
        if let Some(h) = handler {
            h();
        }
    }
}

struct FocusWatcher;

impl CustomApplicationHandler for FocusWatcher {
    fn window_event(
        &mut self,
        _event_loop: &winit::event_loop::ActiveEventLoop,
        _id: winit::window::WindowId,
        _winit_window: Option<&winit::window::Window>,
        slint_window: Option<&slint::Window>,
        event: &winit::event::WindowEvent,
    ) -> EventResult {
        // Drags from Explorer (S-047): winit's file hover and drop events.
        #[cfg(windows)]
        if is_hive_window(slint_window) {
            dnd::windows::window_event(event);
        }
        // The same on X11 (S-115): winit's XDND events.
        #[cfg(target_os = "linux")]
        if is_hive_window(slint_window) {
            dnd::x11::window_event(event);
        }
        match event {
            winit::event::WindowEvent::Focused(f) if is_hive_window(slint_window) => {
                // Observation hook for tests/focus: logs the hive's focus changes.
                if std::env::var_os("KAWARO_DEBUG_FOCUS").is_some() {
                    stderr_line(&format!("hive focus: {f}"));
                }
                focus_changed(*f)
            }
            #[cfg(target_os = "linux")]
            winit::event::WindowEvent::Moved(_) if is_hive_window(slint_window) => {
                if let Some(w) = _winit_window
                    && let Some(x11::PlaceStep::Report((x, y))) = x11_place_step(w, true)
                {
                    X11_PLACE.with(|p| p.borrow_mut().take());
                    WINDOW_REPORT.with(|c| c.set(None));
                    stderr_report_x11(x, y, w.inner_size().to_logical(w.scale_factor()));
                }
            }
            winit::event::WindowEvent::RedrawRequested => {
                // The new surface exists by its first redraw, after its
                // get_xdg_surface, so the data device is bound to it.
                if is_hive_window(slint_window)
                    && _winit_window.is_some()
                    && ATTACH_PENDING.with(|c| c.replace(false))
                {
                    attach_receiver(_winit_window);
                }
                #[cfg(target_os = "linux")]
                if let (true, Some(w)) = (is_hive_window(slint_window), _winit_window)
                    && X11_TOP.with(|c| c.replace(false))
                {
                    w.set_window_level(winit::window::WindowLevel::AlwaysOnTop);
                }
                if let (true, Some(w)) = (is_hive_window(slint_window), _winit_window) {
                    report_window(w);
                }
                // Slint draws right after this hook returns; a zero timer
                // fires on the next loop turn, once the frame is submitted.
                frame_presented();
            }
            _ => {}
        }
        EventResult::Propagate
    }
}

/// Runs the [`after_next_frame`] hook on the next loop turn.
fn frame_presented() {
    if let Some(f) = AFTER_FRAME.with(|h| h.borrow_mut().take()) {
        slint::Timer::single_shot(Duration::ZERO, f);
    }
}

/// Hands a pending activation token to a new winit window.
#[cfg(unix)]
fn token_hook(attrs: winit::window::WindowAttributes) -> winit::window::WindowAttributes {
    use winit::platform::startup_notify::WindowAttributesExtStartupNotify;
    use winit::window::ActivationToken;
    // The hive has no plate (S-074): ask for an alpha surface so the
    // transparent window background shows the desktop.
    #[cfg(target_os = "linux")]
    if platform::hive_window_on_x11() {
        // S-113: the X11 hive is plain, on top and opaque.
        use winit::window::WindowLevel;
        let spec = x11::window_spec_for(false);
        return attrs
            .with_decorations(spec.decorations)
            .with_transparent(spec.transparent)
            .with_window_level(if spec.always_on_top {
                WindowLevel::AlwaysOnTop
            } else {
                WindowLevel::Normal
            });
    }
    let attrs = attrs.with_transparent(true);
    let token = PENDING_TOKEN.lock().ok().and_then(|mut t| t.take());
    match token {
        Some(t) => attrs.with_activation_token(ActivationToken::from_raw(t)),
        None => attrs,
    }
}

/// Selects winit with the software renderer, installs the activation-token
/// hook and the focus watcher. Call once, before creating any window.
///
/// On Wayland, when [`overlay::choose_surface`] gives `Layer` for the
/// compositor's globals and `KAWARO_SURFACE`, winit is wrapped by a thin
/// platform that puts every hive build on a layer-shell overlay (S-018b,
/// ADR 0004); other windows stay winit's.
pub fn init() -> Result<(), slint::PlatformError> {
    #[cfg(all(unix, target_os = "linux"))]
    if layer::start() {
        let winit = i_slint_backend_winit::Backend::builder()
            .with_renderer_name("software")
            .with_window_attributes_hook(token_hook)
            .with_custom_application_handler(Box::new(FocusWatcher))
            .build()?;
        return slint::platform::set_platform(Box::new(platform::Wrap { winit }))
            .map_err(slint::PlatformError::SetPlatformError);
    }
    let selector = slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into());
    #[cfg(unix)]
    let selector = selector.with_winit_window_attributes_hook(token_hook);
    #[cfg(windows)]
    let selector = selector.with_winit_window_attributes_hook(win_window::attributes);
    selector
        .with_winit_custom_application_handler(FocusWatcher)
        .select()
}

/// Binds the drop receiver to the hive surface (Wayland only).
#[cfg(target_os = "linux")]
fn attach_receiver(window: Option<&winit::window::Window>) {
    use winit::raw_window_handle::{
        HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle,
    };
    let Some(w) = window else { return };
    let display = match w.display_handle().map(|h| h.as_raw()) {
        Ok(RawDisplayHandle::Wayland(d)) => d.display.as_ptr() as usize,
        _ => return,
    };
    let surface = match w.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Wayland(s)) => s.surface.as_ptr() as usize,
        _ => return,
    };
    receiver::attach(
        display,
        surface,
        session_generation(),
        drop_accept_anywhere(),
        on_note,
    );
}

#[cfg(not(target_os = "linux"))]
fn attach_receiver(_window: Option<&winit::window::Window>) {}

/// Binds the drop receiver to the catcher on the layer connection (S-018d,
/// S-020), once per drop-mode show, right after its surfaces are made.
#[cfg(target_os = "linux")]
fn attach_layer_receiver(display: usize, surface: usize) {
    if ATTACH_PENDING.with(|c| c.replace(false)) {
        receiver::attach(
            display,
            surface,
            session_generation(),
            drop_accept_anywhere(),
            on_note,
        );
    }
}

/// A note from the drop receiver, on the event loop thread.
#[cfg(target_os = "linux")]
fn on_note(note: receiver::Note) {
    let Some(inner) = DROP_HIVE.with(|h| h.borrow().upgrade()) else {
        return;
    };
    // S-136: a terminal session takes no note, not even a position.
    if inner.terminal.get() {
        return;
    }
    let event = match note {
        receiver::Note::Enter(files) => inner.drop_files(files),
        receiver::Note::Motion(cell) => dnd::Event::Motion(cell),
        receiver::Note::Leave => dnd::Event::Leave,
        receiver::Note::Drop => dnd::Event::Drop,
        receiver::Note::Cancel => dnd::Event::Cancel,
        receiver::Note::PointerEnter => dnd::Event::PointerEnter,
        // The anchor phase on the layer path (S-019 AC9): never the machine.
        receiver::Note::Position(x, y) => {
            // S-136: a note from a session that is not a live drop show only
            // moves nothing, so an old position cannot place the new hive.
            if !inner.session_is_drop.get() {
                return;
            }
            inner.last_point.set(Some((x, y)));
            return layer::position(x, y);
        }
    };
    inner.drag(event);
}

/// S-136: the generation of the shown session, read by the drop receiver so a
/// note queued by an old session is dropped instead of mutating a new one.
static SESSION_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static SESSION_ALLOCATOR: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A process-wide unique session id, so the first session of a rebuilt Hive
/// can never take the id of a queued event from an earlier instance.
fn next_session_generation() -> u64 {
    SESSION_ALLOCATOR.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
}

pub(crate) fn set_session_generation(generation: u64) {
    SESSION_GENERATION.store(generation, std::sync::atomic::Ordering::SeqCst);
}

pub(crate) fn session_generation() -> u64 {
    SESSION_GENERATION.load(std::sync::atomic::Ordering::SeqCst)
}

/// S-136: true when a queued generation still owns the shown session.
pub(crate) fn generation_is_current(queued: u64) -> bool {
    queued == session_generation()
}

/// S-136: the single crossing of a queued receiver or layer note to the main
/// thread. A note stamped with an old session is dropped before the sink, so
/// an old Enter/Drop/Position cannot touch the session that replaced it.
#[cfg(target_os = "linux")]
pub(crate) fn dispatch_stamped_note(generation: u64, note: receiver::Note, sink: receiver::Sink) {
    if !generation_is_current(generation) {
        return;
    }
    sink(note);
}

/// S-136: a test-only bump, so a guard can be proved to reject a queued
/// generation after a new session began.
#[cfg(feature = "testing-hooks")]
#[doc(hidden)]
#[allow(dead_code)]
pub(crate) fn bump_generation_for_test() -> u64 {
    let generation = next_session_generation();
    set_session_generation(generation);
    generation
}

/// S-136: a queued stage reset may only rebuild its own live session.
#[allow(dead_code)]
pub(crate) fn stage_reopen_allowed(terminal: bool, session: u64, queued: u64) -> bool {
    !terminal && session == queued
}

/// S-136: true when the shown session is drop-first, so the receiver accepts
/// the drag anywhere on the surface instead of over a cell only.
pub(crate) fn drop_accept_anywhere() -> bool {
    SHOWN.with(|h| {
        h.borrow().upgrade().is_some_and(|inner| {
            inner.session_is_drop.get() && inner.session_mode.get() == DropMode::DropFirst
        })
    })
}

/// Measurement hook: runs `f` once, right after the next frame is presented.
/// Only works with the backend installed by [`init`].
#[doc(hidden)]
pub fn after_next_frame(f: impl FnOnce() + 'static) {
    AFTER_FRAME.with(|h| *h.borrow_mut() = Some(Box::new(f)));
}

type ChooseFn = Rc<dyn Fn(String)>;
type DismissFn = Rc<dyn Fn()>;
type FilesFn = Rc<dyn Fn(Vec<PathBuf>) -> (String, Vec<HiveCell>)>;
/// S-135: the files and point of a drop-first drop.
type DropFirstFn = Rc<dyn Fn(Vec<PathBuf>, Option<(f64, f64)>)>;
/// S-119: the Run of the stage 2 panel, with its resolved params.
type OptionsRunFn = Rc<dyn Fn(String, toml::Table)>;

struct Inner {
    /// Replaced by a fresh component when `present` gets a token.
    ui: RefCell<HiveWindow>,
    /// Number of components built so far (tests check the rebuild).
    builds: Cell<u32>,
    /// The current component draws on the layer-shell overlay.
    on_layer: Cell<bool>,
    rtl: bool,
    /// The language of the hive, for the texts it builds itself (S-149).
    lang: Lang,
    reduced_motion: bool,
    plan: RefCell<Option<Plan>>,
    /// S-149: the paging state of the shown hive, when its outer queue is
    /// longer than the outer ring.
    paging: RefCell<Option<Paging>>,
    on_choose: RefCell<Option<ChooseFn>>,
    on_dismiss: RefCell<Option<DismissFn>>,
    on_drop_files: RefCell<Option<FilesFn>>,
    /// S-135: the drag flow for the next show and the last drag state.
    drop_mode: Cell<DropMode>,
    dragged: RefCell<Vec<PathBuf>>,
    last_point: Cell<Option<(f64, f64)>>,
    on_drop_first: RefCell<Option<DropFirstFn>>,
    /// S-136: the owning session, its terminal latch, whether it is a drop
    /// show and the mode it captured when it began.
    session: Rc<Cell<u64>>,
    terminal: Rc<Cell<bool>>,
    session_is_drop: Cell<bool>,
    session_mode: Cell<DropMode>,
    /// S-119: the Customize pill, the panel's Run and its Back.
    on_customize: RefCell<Option<ChooseFn>>,
    on_options_run: RefCell<Option<OptionsRunFn>>,
    on_options_cancel: RefCell<Option<DismissFn>>,
    /// The open stage 2 panel, if any.
    stage: RefCell<Option<Rc<stage_two::StageTwoState>>>,
    /// The injected asynchronous preset service (S-143-C).
    preset_service: RefCell<Option<Arc<dyn saved_presets::PresetService>>>,
    /// Ticks the panel's preview and readout while it is open.
    stage_timer: slint::Timer,
    /// The preview scheduler (S-142): one worker thread and one provider for
    /// every panel of this hive, so a panel replacement never starts a
    /// second codec.
    scheduler: Rc<Scheduler>,
    /// Invalidates delayed work within the same S-136 session.
    panel_generation: Cell<u64>,
    /// The Customize hint text in the hive language.
    hint: String,
    /// Pending timer that starts the opening animation after the first frame.
    opener: slint::Timer,
    /// Pending timer that hides the hive at the end of the close animation
    /// (S-017c).
    closer: slint::Timer,
    /// Glass surfaces on this hive (S-017 AC13), kept across rebuilds.
    glass: Cell<bool>,
    /// Hive mode (normal or waiting for a drop), see `dnd`.
    machine: RefCell<dnd::Machine>,
    /// Clock for the drop hive's enter timeout.
    ticker: slint::Timer,
    /// The cells `on_drop_files` gave for the last enter (S-021 AC3).
    found: Cell<usize>,
    /// Where `present_files` looks for thumbnails and file kinds.
    #[cfg(unix)]
    preview_source: RefCell<Option<(PathBuf, thumb::Globs)>>,
    /// The display system and where X11 reads the pointer (S-113).
    #[cfg(target_os = "linux")]
    x11: X11State,
    /// S-149: the placement of the hive on Windows: the pointer and the
    /// work area it was placed on, so a page change plans the page at the
    /// same place and never reads the cursor again.
    #[cfg(windows)]
    win: Cell<Option<win_window::Placement>>,
}

/// What the X11 window path keeps between shows (S-113).
#[cfg(target_os = "linux")]
struct X11State {
    session: Cell<session::Session>,
    source: RefCell<Box<dyn x11::PointerSource>>,
    log: RefCell<x11::PointerLog>,
    /// The position set by the last show on X11.
    position: Cell<Option<(i32, i32)>>,
    /// S-149: the pointer the hive opened at and the root it was placed
    /// on, so a page change is planned at the same place.
    placement: Cell<Option<Placement>>,
    /// The last surface choice line printed.
    line: RefCell<Option<String>>,
}

/// A pointer source that always answers the same pointer (S-149), so the
/// plan of the hive and its page agree on the placement.
#[cfg(all(not(windows), target_os = "linux"))]
struct FixedPointer(Option<x11::Pointer>);

#[cfg(all(not(windows), target_os = "linux"))]
impl x11::PointerSource for FixedPointer {
    fn pointer(&self) -> Option<x11::Pointer> {
        self.0
    }
}

/// S-149: the paging state of a hive whose outer queue is longer than the
/// outer ring. The ring 1 cells stay on every page, the outer queue keeps
/// every action of the registry in its order, and `page` is the page shown
/// now.
struct Paging {
    /// Every cell of the selection, in the registry order. The ring 1
    /// cells and the outer queue are split again for every placement,
    /// because the screen decides how many cells fit in ring 1.
    cells: Vec<HiveCell>,
    /// The ring 1 cells of the current placement, the same on every page.
    ring1: Vec<HiveCell>,
    /// The whole outer queue of the current placement, in the registry
    /// order.
    outer: Vec<HiveCell>,
    /// The page shown now, 0 based.
    page: usize,
    /// The rings the hive was laid out for.
    min_rings: i32,
    /// The action cells on a page. It follows the placement: the More cell
    /// takes the last slot the screen accepts.
    size: usize,
    /// The accepted outer-ring slots of the current placement (S-151).
    outer_slots: usize,
}

/// True when the id is the id of the More cell (S-149), the control that
/// pages the outer queue and never an action.
fn is_more_id(id: &str) -> bool {
    matches!(layout::activation(id), layout::Activation::More)
}

/// The root size used to centre the hive when the pointer is unreadable.
#[cfg(target_os = "linux")]
const X11_FALLBACK_ROOT: (u32, u32) = (1280, 800);

impl Inner {
    fn visible(&self) -> bool {
        self.ui.borrow().window().is_visible()
    }

    /// S-136: a new show owns a new session and captures its mode, so a later
    /// set_drop_mode cannot change the running show.
    fn begin_session(&self, drop: bool, mode: DropMode) {
        let generation = next_session_generation();
        self.session.set(generation);
        crate::set_session_generation(generation);
        self.terminal.set(false);
        self.ui.borrow().invoke_reset_hint();
        self.session_is_drop.set(drop);
        self.session_mode.set(mode);
        self.dragged.borrow_mut().clear();
        self.last_point.set(None);
        self.found.set(0);
        self.closer.stop();
        self.ui.borrow().set_closing(false);
        *self.machine.borrow_mut() = dnd::Machine::new();
    }

    /// S-136: the drop-first handoff. The session is terminal before anything
    /// external runs, the drop surface closes at once with no dismissal
    /// callback, and the files and point are handed over exactly once.
    fn finish_drop_first(&self, files: Vec<PathBuf>, at: Option<(f64, f64)>) {
        self.terminal.set(true);
        self.teardown();
        {
            let ui = self.ui.borrow();
            ui.set_closing(false);
            ui.hide().ok();
        }
        if let Some(f) = self.on_drop_first.borrow().clone() {
            f(files, at);
        }
    }

    /// S-136: one drop from an X11 or Windows adapter, through the same
    /// session table as the Wayland receiver notes.
    pub(crate) fn drop_on(&self, cell: Option<i32>) {
        let motion = cell.and_then(|c| usize::try_from(c).ok());
        self.drag(dnd::Event::Motion(motion));
        self.drag(dnd::Event::Drop);
    }

    fn close(&self) {
        self.closer.stop();
        self.ui.borrow().set_closing(false);
        self.teardown();
        self.ui.borrow().hide().ok();
    }

    /// Everything a close does at once: forget the focus first (hiding
    /// drops focus, and that must not be reported as a dismissal), stop the
    /// timers, reset the machine and free the pictures. An animated close
    /// (S-017c) does this at once and hides after `Tokens.hive-close`.
    fn teardown(&self) {
        WAS_FOCUSED.with(|c| c.set(false));
        self.opener.stop();
        self.ticker.stop();
        *self.machine.borrow_mut() = dnd::Machine::new();
        // S-136: a closed session keeps no drag payload, place or preview; the
        // immutable render plan stays until the next show, so the drawn cells
        // still answer where they are while the terminal guard blocks any
        // reuse of the session and its files.
        self.dragged.borrow_mut().clear();
        self.last_point.set(None);
        self.found.set(0);
        ATTACH_PENDING.with(|c| c.set(false));
        #[cfg(target_os = "linux")]
        receiver::detach();
        // A closed hive ends an Explorer drag (S-067).
        #[cfg(windows)]
        dnd::windows::hive_closed();
        #[cfg(target_os = "linux")]
        dnd::x11::hive_closed();
        let ui = self.ui.borrow();
        ui.invoke_reset_hint();
        ui.set_highlight(-1);
        // Never keep a picture while hidden (S-018 AC24, AC27).
        ui.set_preview_image(slint::Image::default());
        ui.set_preview_icon(slint::Image::default());
        drop(ui);
        // S-119: a closed hive keeps no stage 2 panel or picture.
        // S-142: the panel's preview work stops with it, and its stamp is
        // dropped, so a late result never reaches a newer panel.
        self.end_stage();
    }

    /// Ends the stage 2 panel: no timer, no state, no picture (S-119). A
    /// normal show calls it, so the panel never outlives its request.
    ///
    /// S-142: the panel's preview work is cancelled and its stamp is
    /// dropped, so a result that arrives after the panel closed never
    /// reaches a newer panel.
    fn end_stage(&self) {
        self.panel_generation
            .set(self.panel_generation.get().wrapping_add(1));
        self.stage_timer.stop();
        let stage = self.stage.borrow_mut().take();
        if let Some(stage) = stage {
            stage.detach_preview();
            // S-143-C: the named preset poller is dropped with the panel, so
            // a late reply of a closed panel never reaches a replacement.
            stage.detach_preset_service();
        }
        let ui = self.ui.borrow();
        ui.set_stage_two(false);
        ui.set_stage_preview(false);
        ui.set_stage_preview_image(slint::Image::default());
        ui.set_stage_preview_label("".into());
        ui.set_stage_preview_bytes("".into());
        ui.set_stage_preview_status("".into());
        ui.set_stage_preview_encode(false);
        // S-143-C: the saved preset controls leave with the panel.
        ui.set_stage_named_presets_available(false);
        ui.set_stage_preset_name("".into());
        ui.set_stage_preset_status("".into());
        ui.set_stage_preset_pending(false);
        ui.set_stage_preset_read_only(false);
        ui.set_stage_preset_can_save(false);
    }

    /// Shows the panel of `state` in the already shown window and starts
    /// polling its preview and readout (S-119).
    fn open_stage(self: &Rc<Self>, state: Rc<stage_two::StageTwoState>) {
        {
            let ui = self.ui.borrow();
            if !ui.get_stage_two() {
                let highlight = ui.get_highlight();
                ui.set_return_highlight(if highlight >= 0 {
                    highlight
                } else {
                    ui.get_hinted_cell()
                });
            }
        }
        self.end_stage();
        // S-142: the panel gets the scheduler of the hive, the session and
        // the panel id. The id changes with every panel, so a result of an
        // older panel never reaches this one.
        let session = self.session.get();
        let panel = self.panel_generation.get();
        state.attach_preview(self.scheduler.clone(), session, panel);
        // S-143-C: the named presets are a secondary control of the panel.
        // The service is injected by the daemon; without one the panel shows
        // no saved presets at all. The attach starts the stamped list of
        // this action's presets.
        let preset_service = self.preset_service.borrow().clone();
        if let Some(service) = preset_service {
            state.attach_preset_service(service, session, panel);
        }
        let (run, reset, back) = stage_two::buttons(state.lang());
        let labels = stage_two::preset_labels(state.lang());
        {
            let ui = self.ui.borrow();
            // False first, so a reopened panel builds fresh controls.
            ui.set_stage_two(false);
            ui.set_stage_title(state.title().as_str().into());
            ui.set_stage_options(state.rows());
            ui.set_stage_presets(state.presets());
            ui.set_stage_readout(state.readout().as_str().into());
            ui.set_stage_error("".into());
            ui.set_stage_preview_note(state.preview_note().unwrap_or("").into());
            ui.set_stage_preview(state.preview_available());
            ui.set_stage_preview_image(slint::Image::default());
            ui.set_stage_preview_label(state.preview_label().as_str().into());
            ui.set_stage_preview_bytes("".into());
            ui.set_stage_preview_status("".into());
            ui.set_stage_preview_encode(state.encode_offered());
            ui.set_stage_encode_text(stage_two::encode_hint(state.lang()).into());
            ui.set_stage_run_text(run.into());
            ui.set_stage_reset_text(reset.into());
            ui.set_stage_back_text(back.into());
            // S-143-C: the saved preset controls and their labels.
            ui.set_stage_named_presets(state.named_presets());
            ui.set_stage_named_presets_available(state.named_presets_available());
            ui.set_stage_preset_name(state.preset_name().as_str().into());
            ui.set_stage_preset_status(state.preset_status().as_str().into());
            ui.set_stage_preset_pending(state.preset_pending());
            ui.set_stage_preset_read_only(state.preset_read_only());
            ui.set_stage_preset_can_save(state.can_save_preset());
            ui.set_stage_preset_name_label(labels.name.as_str().into());
            ui.set_stage_preset_save_text(labels.save.as_str().into());
            ui.set_stage_preset_apply_text(labels.apply.as_str().into());
            ui.set_stage_preset_rename_text(labels.rename.as_str().into());
            ui.set_stage_preset_delete_text(labels.delete.as_str().into());
            ui.set_stage_preset_review_text(labels.review.as_str().into());
            ui.set_stage_two(true);
        }
        *self.stage.borrow_mut() = Some(state.clone());
        state.request_preview();
        let weak = Rc::downgrade(self);
        let stage = Rc::downgrade(&state);
        self.stage_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(16),
            move || {
                dispatch_stage_update(&weak, (session, panel), |ui| {
                    let Some(stage) = stage.upgrade() else { return };
                    if let Some(update) = stage.poll_preview() {
                        apply_preview(ui, &update, stage.lang());
                    }
                    ui.set_stage_readout(stage.readout().as_str().into());
                    // S-143-C: the saved preset replies are polled here, so
                    // the panel never waits for the store.
                    if let Some(update) = stage.poll_preset(session, panel) {
                        apply_preset_update(ui, &update);
                        if update.rebuild {
                            // A named preset was applied: the controls are
                            // rebuilt, so the fields the user edited show
                            // the applied values again, like the action
                            // preset path does.
                            ui.set_stage_two(false);
                            ui.set_stage_options(stage.rows());
                            ui.set_stage_readout(stage.readout().as_str().into());
                            ui.set_stage_error("".into());
                            ui.set_stage_two(true);
                        }
                    }
                });
            },
        );
    }

    /// Rebuild only this panel instance after a Reset or preset. The old
    /// native controls are discarded without changing the owning session.
    fn reopen_stage(self: &Rc<Self>) {
        if self.terminal.get() {
            return;
        }
        let Some(state) = self.stage.borrow().clone() else {
            return;
        };
        self.open_stage(state);
    }

    /// One option change from the panel (S-119): write the value, then show
    /// the resolved error in the panel or clear it and refresh the readout.
    fn set_option(&self, index: i32, numeric: f32, text: &str) {
        // S-136: a terminal session takes no option changes.
        if self.terminal.get() {
            return;
        }
        let Some(stage) = self.stage.borrow().clone() else {
            return;
        };
        stage.set_value(index, numeric, text);
        match stage.resolved() {
            Ok(_) => {
                let ui = self.ui.borrow();
                ui.set_stage_error("".into());
                ui.set_stage_readout(stage.readout().as_str().into());
            }
            Err(error) => {
                self.ui.borrow().set_stage_error(error.to_string().into());
            }
        }
    }

    /// The user driven close (S-017c AC8): `on_choose` and `on_dismiss` run
    /// in the same turn as before, and the surface stays for the 90 ms of
    /// `Tokens.hive-close` while the hive fades and shrinks. A probing drop
    /// show has drawn nothing and closes at once (AC9); so does reduced
    /// motion. `present` during the close cancels it (`close`).
    fn animate_close(&self) {
        let probing = self.machine.borrow().state() == dnd::State::Probing;
        if self.reduced_motion || probing {
            return self.close();
        }
        self.teardown();
        let ui = self.ui.borrow();
        ui.set_closing(true);
        let w = ui.as_weak();
        let session = self.session.clone();
        let generation = session.get();
        self.closer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(tokens::HIVE_CLOSE_MS),
            move || {
                // S-136: a close queued by an old session never hides a new one.
                if session.get() != generation {
                    return;
                }
                if let Some(ui) = w.upgrade() {
                    ui.set_closing(false);
                    ui.hide().ok();
                }
            },
        );
    }

    /// Ends the shown hive for a new show, without `on_dismiss` (S-022
    /// decision 8). Returns the reason the replaced show prints: `replaced`
    /// for a probing show, none for any other or a hidden one.
    fn replace(&self) -> Option<&'static str> {
        if !self.visible() {
            return None;
        }
        let probing = self.machine.borrow().state() == dnd::State::Probing;
        self.close();
        probing.then_some("replaced")
    }

    /// Starts the opening animation: at once with reduced motion, else
    /// after the first frame (on the layer path, the first drawn one).
    fn open(&self) {
        let ui = self.ui.borrow();
        if self.reduced_motion {
            ui.set_opened(true);
            return;
        }
        let w = ui.as_weak();
        let session = self.session.clone();
        let generation = session.get();
        let start = move || {
            // S-136: an opening queued by an old session animates nothing.
            if session.get() != generation {
                return;
            }
            if let Some(ui) = w.upgrade() {
                ui.set_opened(true);
            }
        };
        #[cfg(target_os = "linux")]
        if self.on_layer.get() {
            return layer::after_drawn(start);
        }
        self.opener
            .start(slint::TimerMode::SingleShot, Duration::ZERO, start);
    }

    /// Shows `plan` in the window and keeps it for picking.
    fn apply(&self, centre: &str, plan: Plan) {
        self.set_plan(plan);
        let ui = self.ui.borrow();
        ui.set_centre_text(centre.into());
        ui.set_centre_label(centre.into());
        // A note never outlives its show (S-108).
        ui.set_centre_message("".into());
        ui.set_centre_suggestion("".into());
    }

    /// The cells, size and centre of `plan`, without touching the texts.
    fn set_plan(&self, plan: Plan) {
        let ui = self.ui.borrow();
        let data: Vec<CellData> = plan
            .cells
            .iter()
            .map(|p| {
                let icon = icons::image(&p.cell.icon);
                CellData {
                    x: p.x,
                    y: p.y,
                    code: p.cell.code.as_str().into(),
                    label: p.cell.label.as_str().into(),
                    has_icon: icon.is_some(),
                    icon: icon.unwrap_or_default(),
                    ring: p.axial.distance(),
                    enabled: p.cell.enabled,
                    reason: p.cell.reason.as_str().into(),
                    customize: p.cell.customize,
                }
            })
            .collect();
        ui.invoke_reset_hint();
        ui.set_cells(ModelRc::new(VecModel::from(data)));
        ui.set_hex_r(plan.layout.radius);
        ui.set_centre_x(plan.layout.origin.0);
        ui.set_centre_y(plan.layout.origin.1);
        ui.set_win_w(plan.width);
        ui.set_win_h(plan.height);
        ui.set_rtl(self.rtl);
        ui.set_customize_hint(self.hint.as_str().into());
        #[cfg(target_os = "linux")]
        receiver::set_plan(Some(plan.clone()));
        *self.plan.borrow_mut() = Some(plan);
    }

    /// S-149: starts the paging of a show with `cells` and returns the
    /// cells its plan takes. A show whose outer queue fits in the outer ring
    /// keeps today's placement and gets no More cell.
    fn start_paging(&self, cells: &[HiveCell], min_rings: i32) -> Vec<HiveCell> {
        let mut paging = Paging {
            cells: cells.to_vec(),
            ring1: Vec::new(),
            outer: Vec::new(),
            page: 0,
            min_rings,
            size: layout::PAGE_SIZE,
            outer_slots: layout::RING2,
        };
        // The unconstrained placement: the whole ring 1 and the whole outer
        // ring fit.
        let page_cells = self.page_cells_for(&mut paging, layout::RING1, layout::RING2);
        *self.paging.borrow_mut() = Some(paging);
        page_cells
    }

    /// S-149: the cells of the page: the ring 1 cells and the outer cells
    /// of the page, the More cell last.
    fn page_cells(&self, paging: &Paging) -> Vec<HiveCell> {
        let mut cells = paging.ring1.clone();
        cells.extend(layout::page_for_slots(
            &paging.outer,
            paging.page,
            paging.outer_slots,
            self.lang,
        ));
        cells
    }

    /// S-149 / S-151: the cells of the page for a placement that holds
    /// `ring1_slots` cells in ring 1 and `outer_slots` in the outer ring.
    /// The queue and the size of the page follow the placement, so every
    /// action of the selection stays reachable and nothing reserves ring-1
    /// slots when everything fits on one page.
    fn page_cells_for(
        &self,
        paging: &mut Paging,
        ring1_slots: usize,
        outer_slots: usize,
    ) -> Vec<HiveCell> {
        let (ring1, outer) = layout::split_for_placement(&paging.cells, ring1_slots, outer_slots);
        paging.ring1 = ring1;
        paging.outer = outer;
        paging.size = layout::page_size(outer_slots);
        paging.outer_slots = outer_slots;
        self.page_cells(paging)
    }

    /// S-149: the cells of the page for a hive placed at `anchor` on a
    /// `screen` sized output. The size of the page follows the placement:
    /// it holds as many actions as the screen accepts, and the More cell
    /// takes the last slot. `None` when the shown hive does not page.
    #[cfg(target_os = "linux")]
    fn page_cells_at(
        &self,
        anchor: Option<(f32, f32)>,
        screen: (u32, u32),
    ) -> Option<Vec<HiveCell>> {
        let mut slot = self.paging.borrow_mut();
        let paging = slot.as_mut()?;
        let (ring1_slots, outer_slots) = layout::accepted_slots(self.rtl, screen, anchor);
        Some(self.page_cells_for(paging, ring1_slots, outer_slots))
    }

    /// S-149: the cells of the page for the Windows placement: the page
    /// holds as many actions as the work area accepts and the More cell
    /// takes the last slot. The placement is the one of the show, never a
    /// new cursor reading.
    #[cfg(windows)]
    fn page_cells_at_win(&self, placement: win_window::Placement) -> Option<Vec<HiveCell>> {
        let mut slot = self.paging.borrow_mut();
        let paging = slot.as_mut()?;
        let (screen, anchor) = placement.screen_and_anchor();
        let (ring1_slots, outer_slots) = layout::accepted_slots(self.rtl, screen, Some(anchor));
        Some(self.page_cells_for(paging, ring1_slots, outer_slots))
    }

    /// S-149: the cells of the page for the X11 placement at `pointer`:
    /// the hive opens at the pointer and the root decides how many slots
    /// it accepts.
    #[cfg(all(not(windows), target_os = "linux"))]
    fn page_cells_at_pointer(&self, pointer: Option<x11::Pointer>) -> Option<Vec<HiveCell>> {
        let (anchor, screen) = match pointer {
            Some(p) => {
                let clamp = |v: i32, size: u32| v.clamp(0, (size as i32 - 1).max(0));
                (
                    Some((clamp(p.x, p.root_w) as f32, clamp(p.y, p.root_h) as f32)),
                    (p.root_w, p.root_h),
                )
            }
            None => (None, X11_FALLBACK_ROOT),
        };
        self.page_cells_at(anchor, screen)
    }

    /// S-149: the plan of the page, laid out the way the shown hive was.
    #[cfg(windows)]
    fn page_plan(&self, cells: Vec<HiveCell>, min_rings: i32) -> Plan {
        // S-149: the page is planned at the placement of the show. The
        // cursor is read once, at the show, and never again.
        let placement = self.win.get().unwrap_or_else(|| {
            let placement = win_window::placement();
            self.win.set(Some(placement));
            placement
        });
        win_window::plan_at(cells, self.rtl, min_rings, placement).0
    }

    /// S-149: the plan of the page, laid out the way the shown hive was.
    #[cfg(all(not(windows), target_os = "linux"))]
    fn page_plan(&self, cells: Vec<HiveCell>, min_rings: i32) -> Plan {
        if self.x11.session.get() == session::Session::X11 {
            // S-149: the hive stays where it opened, so the page is planned
            // at the same place.
            let pointer = self
                .x11
                .placement
                .get()
                .map(|((x, y), (w, h))| x11::Pointer {
                    x: x.round() as i32,
                    y: y.round() as i32,
                    root_w: w,
                    root_h: h,
                });
            let (plan, _at) = x11::plan_with(
                &FixedPointer(pointer),
                X11_FALLBACK_ROOT,
                cells,
                self.rtl,
                min_rings,
                &mut self.x11.log.borrow_mut(),
                &mut |l| stderr_line(l),
            );
            plan
        } else if self.on_layer.get()
            && let Some(plan) = layer::replan(&cells)
        {
            plan
        } else {
            layout::plan_rings(cells, self.rtl, min_rings)
        }
    }

    /// S-149: the plan of the page, laid out the way the shown hive was.
    #[cfg(all(not(windows), not(target_os = "linux")))]
    fn page_plan(&self, cells: Vec<HiveCell>, min_rings: i32) -> Plan {
        layout::plan_rings(cells, self.rtl, min_rings)
    }

    /// S-149: shows the next or the previous page of the outer queue. The
    /// session, the selection, the drag state and the window size stay; only
    /// the outer cells move. `keep_more` keeps the focus on the More cell,
    /// where the pointer and the keyboard are.
    fn change_page(&self, delta: i32, keep_more: bool) {
        // S-149: a terminal, hidden or closing hive does not page. The
        // session owns the cells and nothing else may move them.
        if self.terminal.get() || !self.visible() || self.ui.borrow().get_closing() {
            return;
        }
        let Some(mut paging) = self.paging.borrow_mut().take() else {
            return;
        };
        let pages = layout::pages_for_slots(&paging.outer, paging.outer_slots);
        if pages <= 1 {
            // One page: there is nothing to page.
            *self.paging.borrow_mut() = Some(paging);
            return;
        }
        paging.page = (paging.page as i32 + delta).rem_euclid(pages as i32) as usize;
        let cells = self.page_cells(&paging);
        let plan = self.page_plan(cells, paging.min_rings);
        // The focus follows the page: the More cell stays, or the first
        // action cell of the new page takes it.
        let wanted = if keep_more {
            Some(layout::MORE_ID.to_string())
        } else {
            paging
                .outer
                .get(paging.page * paging.size)
                .map(|c| c.id.clone())
        };
        let index = wanted
            .as_deref()
            .and_then(|id| plan.cells.iter().position(|p| p.cell.id == id))
            .map(|i| i as i32);
        *self.paging.borrow_mut() = Some(paging);
        self.set_plan(plan);
        self.machine.borrow_mut().reset_idle(Instant::now());
        if let Some(index) = index {
            self.ui.borrow().set_highlight(index);
        }
    }

    /// Puts `files` in the centre cell (S-018h): one file's cached thumbnail,
    /// downscaled to the physical side of the square inscribed in the centre
    /// hexagon, else the icon of the files' common kind with their shared
    /// format code. One file names the centre by its file name; several keep
    /// `centre`. No files shows no preview.
    #[cfg(unix)]
    fn set_preview(&self, centre: &str, files: &[PathBuf]) {
        let ui = self.ui.borrow();
        ui.set_preview_count(files.len() as i32);
        ui.set_preview_image(slint::Image::default());
        ui.set_preview_icon(slint::Image::default());
        ui.set_preview_code("".into());
        if files.is_empty() {
            return;
        }
        let names: Vec<String> = files
            .iter()
            .map(|f| {
                f.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            })
            .collect();
        ui.set_centre_label(if files.len() == 1 { &names[0] } else { centre }.into());
        let code = names
            .iter()
            .map(|n| thumb::format_code(n))
            .reduce(|a, b| if a == b { a } else { None });
        ui.set_preview_code(code.flatten().unwrap_or_default().into());
        let source = self.preview_source.borrow();
        if let ([file], Some((thumbnails, _))) = (files, source.as_ref())
            && let Some(path) = thumb::find_thumbnail(thumbnails, file)
        {
            let side = (3.0 - 3f32.sqrt()) * ui.get_hex_r() * ui.window().scale_factor();
            if let Some(buf) = preview::decode_fit(&path, side.floor().max(1.0) as u32) {
                debug_preview(&format!("thumb {} {}", buf.width(), buf.height()));
                ui.set_preview_image(slint::Image::from_rgba8(buf));
                return;
            }
        }
        let kind = match source.as_ref() {
            Some((_, globs)) => thumb::common_kind(names.iter().map(|n| thumb::kind_for(globs, n))),
            None => thumb::Kind::File,
        };
        debug_preview(&format!("icon {}", kind.icon()));
        ui.set_preview_icon(icons::image(kind.icon()).unwrap_or_default());
    }

    /// The drag entered with `files`: lays out their actions in the same
    /// two-ring window, so the centre does not move under the drag. Returns
    /// the machine event: a probing show with no cell is rejected and hides
    /// without the centre text (S-021).
    fn drop_files(&self, files: Vec<PathBuf>) -> dnd::Event {
        let state = self.machine.borrow().state();
        if !matches!(
            state,
            dnd::State::Probing | dnd::State::Waiting | dnd::State::Over(_)
        ) {
            return dnd::Event::Enter;
        }
        let f = self.on_drop_files.borrow().clone();
        self.dragged.replace(files.clone());
        #[cfg(unix)]
        let dragged = files.clone();
        let (centre, cells) = f.map(|f| f(files)).unwrap_or_default();
        self.found.set(cells.len());
        if state == dnd::State::Probing && cells.is_empty() {
            return dnd::Event::Reject;
        }
        // S-135: drop-first shows the hint only, with no action cells; the
        // drop is accepted anywhere on the surface.
        if self.session_mode.get() == DropMode::DropFirst && !cells.is_empty() {
            self.apply(&centre, layout::plan_rings(Vec::new(), self.rtl, 2));
            // S-136 private harness evidence: the hint really applied zero
            // action cells, read from the model, not from the canvas.
            if std::env::var_os("KAWARO_DEBUG_FOCUS").is_some() {
                let cells = self.ui.borrow().get_cells().row_count();
                stderr_line(&format!("hive drop hint: cells={cells}"));
            }
            #[cfg(unix)]
            self.set_preview(&centre, &dragged);
            return dnd::Event::Enter;
        }
        // On the layer path the hive keeps the place and box it took at the
        // pointer (S-019d).
        // S-149: the cells of the first page; a short outer queue keeps
        // today's placement.
        let cells = self.start_paging(&cells, 2);
        // S-149 / S-151: the first page follows the placement like every
        // later page, so the page size, the More cell and the plan agree
        // with the edge the hive sits at.
        #[cfg(windows)]
        let plan = {
            let placement = self.win.get().unwrap_or_else(|| {
                let placement = win_window::placement();
                self.win.set(Some(placement));
                placement
            });
            let page = self
                .page_cells_at_win(placement)
                .unwrap_or_else(|| cells.clone());
            win_window::plan_at(page, self.rtl, 2, placement).0
        };
        #[cfg(all(not(windows), target_os = "linux"))]
        let plan =
            layer::replan(&cells).unwrap_or_else(|| layout::plan_rings(cells.clone(), self.rtl, 2));
        #[cfg(all(not(windows), not(target_os = "linux")))]
        let plan = layout::plan_rings(cells, self.rtl, 2);
        self.apply(&centre, plan);
        // The dragged files in the centre, by the S-018h rules (S-019f).
        #[cfg(unix)]
        self.set_preview(&centre, &dragged);
        dnd::Event::Enter
    }

    /// Feeds a drag or clock event to the mode machine and acts on the result
    /// (S-136): one session owns the selection, commit and dismissal are
    /// mutually exclusive, and a terminal session ignores every late event.
    fn drag(&self, event: dnd::Event) {
        if self.terminal.get() {
            return;
        }
        // Why: S-135 called the drop-first handoff on every Drop, next to the
        // choose of the same event, so one drop could submit and reopen. The
        // handoff now has its own branch, before the machine maps a Drop in
        // Waiting to a dismissal, and only in a drop-first drop show.
        if matches!(event, dnd::Event::Drop)
            && self.session_is_drop.get()
            && self.session_mode.get() == DropMode::DropFirst
            && self.found.get() > 0
            && matches!(
                self.machine.borrow().state(),
                dnd::State::Probing | dnd::State::Waiting | dnd::State::Over(_)
            )
        {
            let files = self.dragged.take();
            if !files.is_empty() {
                self.finish_drop_first(files, self.last_point.get());
                return;
            }
        }
        // A normal show (not a drop show) has no drag machine effects.
        if !self.session_is_drop.get() {
            return;
        }
        // S-149 / S-151: a drop on the More cell is not a choice. The hive
        // pages the outer queue and stays open, but the drag session is
        // over: the hive waits for a click instead, with the dropped files
        // kept, the cells taking the pointer again and the keyboard closing
        // it.
        if matches!(event, dnd::Event::Drop) {
            let over = self.machine.borrow().state();
            if let dnd::State::Over(i) = over
                && self.is_more_cell(i)
            {
                // The click-to-choose state comes first, so the page change
                // below refreshes the idle clock of that state.
                self.machine.borrow_mut().enter_choose(Instant::now());
                // On the layer path the hive subsurface takes the pointer
                // again and the catcher takes the clicks outside it.
                #[cfg(target_os = "linux")]
                if self.on_layer.get() {
                    layer::enter_choose();
                }
                self.change_page(1, true);
                return;
            }
        }
        let before = self.machine.borrow().state();
        let state = self.machine.borrow_mut().handle(event, Instant::now());
        // Its line before the hide unmaps the catcher.
        #[cfg(target_os = "linux")]
        layer::probed(before, state, event, self.found.get());
        #[cfg(not(target_os = "linux"))]
        let _ = before;
        // A probed show opens at its reveal (S-022).
        if before == dnd::State::Probing && state == dnd::State::Waiting {
            self.open();
        }
        match state {
            dnd::State::Over(i) => self.ui.borrow().set_highlight(i as i32),
            dnd::State::Waiting => self.ui.borrow().set_highlight(-1),
            dnd::State::Running(i) => {
                self.choose(i as i32);
                // S-136: a drop on a disabled cell submits nothing and ends
                // the session like any other drop off a cell.
                if !self.terminal.get() {
                    self.dismiss_inner(false);
                }
            }
            // A probing show has drawn nothing and hides at once (S-017 AC9).
            dnd::State::Hidden => self.dismiss_inner(before == dnd::State::Probing),
            _ => {}
        }
    }

    /// Focus left the hive: closes it, except while probing or waiting for
    /// a drop.
    fn focus_lost(&self) {
        let state = self
            .machine
            .borrow_mut()
            .handle(dnd::Event::FocusLost, Instant::now());
        if !matches!(
            state,
            dnd::State::Probing | dnd::State::Waiting | dnd::State::Over(_)
        ) {
            self.dismiss();
        }
    }

    /// True when the cell at `index` of the shown plan is the More cell
    /// (S-149), the control that pages the outer queue.
    fn is_more_cell(&self, index: usize) -> bool {
        let plan = self.plan.borrow();
        let Some(cell) = plan.as_ref().and_then(|p| p.cells.get(index)) else {
            return false;
        };
        is_more_id(&cell.cell.id)
    }

    fn choose(&self, index: i32) {
        // S-136: a terminal session submits nothing, not twice and not later.
        if self.terminal.get() {
            return;
        }
        // A disabled cell chooses nothing and the hive stays open (S-108).
        let id = self.plan.borrow().as_ref().and_then(|p| {
            usize::try_from(index)
                .ok()
                .and_then(|i| p.cells.get(i))
                .filter(|c| c.cell.enabled)
                .map(|c| c.cell.id.clone())
        });
        let Some(id) = id else { return };
        // One callback per show: a click or a key during the close (S-017c
        // AC8) adds nothing.
        if !self.visible() || self.ui.borrow().get_closing() {
            return;
        }
        // S-149: the More cell is a control of the hive. It pages the outer
        // queue, it never runs an action and never ends the session.
        if is_more_id(&id) {
            self.change_page(1, true);
            return;
        }
        // S-136: the session is terminal before the external callback runs.
        self.terminal.set(true);
        self.animate_close();
        let f = self.on_choose.borrow().clone();
        if let Some(f) = f {
            f(id);
        }
    }

    fn dismiss(&self) {
        let probing = self.machine.borrow().state() == dnd::State::Probing;
        self.dismiss_inner(probing);
    }

    /// Dismisses with the close at once when `instant` (a probing show has
    /// drawn nothing, S-017 AC9), and with the animated close otherwise.
    /// `on_dismiss` runs in the same turn as before, once per show.
    fn dismiss_inner(&self, instant: bool) {
        // S-136: one terminal end per session; late dismissals add nothing.
        if self.terminal.get() {
            return;
        }
        self.terminal.set(true);
        if !self.visible() || self.ui.borrow().get_closing() {
            return;
        }
        if instant {
            self.close();
        } else {
            self.animate_close();
        }
        let f = self.on_dismiss.borrow().clone();
        if let Some(f) = f {
            f();
        }
    }
}

/// The hive popup. One per process; `present` reuses its window unless it
/// has an activation token.
pub struct Hive {
    inner: Rc<Inner>,
}

impl Hive {
    pub fn new(lang: Lang) -> Result<Self, slint::PlatformError> {
        let reduced_motion = motion::detect();
        // The glass surfaces (S-017 AC13) with `KAWARO_GLASS` as the test
        // and demo switch; the compositor blur detection of S-017d drives
        // `set_glass` in the daemon.
        let glass = std::env::var("KAWARO_GLASS")
            .ok()
            .as_deref()
            .and_then(motion::parse_env)
            .unwrap_or(false);
        let inner = Rc::new(Inner {
            ui: RefCell::new(build_window(reduced_motion, glass)?),
            builds: Cell::new(1),
            on_layer: Cell::new(built_on_layer()),
            rtl: lang.rtl(),
            lang,
            reduced_motion,
            plan: RefCell::new(None),
            paging: RefCell::new(None),
            on_choose: RefCell::new(None),
            on_dismiss: RefCell::new(None),
            on_drop_files: RefCell::new(None),
            drop_mode: Cell::new(DropMode::ChooseDuringDrag),
            dragged: RefCell::new(Vec::new()),
            last_point: Cell::new(None),
            on_drop_first: RefCell::new(None),
            session: Rc::new(Cell::new(0)),
            terminal: Rc::new(Cell::new(false)),
            session_is_drop: Cell::new(false),
            session_mode: Cell::new(DropMode::ChooseDuringDrag),
            on_customize: RefCell::new(None),
            on_options_run: RefCell::new(None),
            on_options_cancel: RefCell::new(None),
            stage: RefCell::new(None),
            preset_service: RefCell::new(None),
            stage_timer: slint::Timer::default(),
            scheduler: Scheduler::new(),
            panel_generation: Cell::new(0),
            hint: stage_two::customize_hint(lang).to_string(),
            opener: slint::Timer::default(),
            closer: slint::Timer::default(),
            glass: Cell::new(glass),
            machine: RefCell::new(dnd::Machine::new()),
            ticker: slint::Timer::default(),
            found: Cell::new(0),
            #[cfg(unix)]
            preview_source: RefCell::new(None),
            #[cfg(target_os = "linux")]
            x11: X11State {
                session: Cell::new(session::current()),
                source: RefCell::new(Box::new(x11_pointer::Live)),
                log: RefCell::new(x11::PointerLog::default()),
                position: Cell::new(None),
                placement: Cell::new(None),
                line: RefCell::new(None),
            },
            #[cfg(windows)]
            win: Cell::new(None),
        });
        wire(&inner);
        let w = Rc::downgrade(&inner);
        ON_FOCUS_LOST.with(|h| {
            *h.borrow_mut() = Some(Rc::new(move || {
                if let Some(i) = w.upgrade() {
                    i.focus_lost();
                }
            }))
        });

        Ok(Self { inner })
    }

    /// Lays out up to 6 cells in ring 1 and 12 in ring 2 (overflow from ring 1
    /// moves to ring 2 ahead of the ring-2 cells, beyond 18 is dropped, a short
    /// ring 1 is not filled from ring 2), sets the centre text, and shows the
    /// window, activating it with `token` when given. On Wayland the compositor
    /// places the window, normally centred.
    pub fn present(
        &self,
        centre: &str,
        cells: Vec<HiveCell>,
        token: Option<String>,
    ) -> Result<(), slint::PlatformError> {
        self.present_at(centre, cells, token, None)
    }

    /// [`Hive::present`] with the pointer position `at` in global logical
    /// coordinates (`kawaro open --at`, S-110). The layer path places the
    /// hive there at once; the window path ignores it.
    pub fn present_at(
        &self,
        centre: &str,
        cells: Vec<HiveCell>,
        token: Option<String>,
        at: Option<(f64, f64)>,
    ) -> Result<(), slint::PlatformError> {
        self.show(centre, cells, 1, token, None, false, &[], at)
    }

    /// [`Hive::present`] with the selected `files` in the centre cell
    /// (S-018h): one file's cached thumbnail or the files' kind icon, and for
    /// several a stack of two hexagons with their count. `centre` is the
    /// selection text, read by screen readers for several files and shown
    /// on no hover only when there is no file. The layout is `present`'s.
    #[cfg(unix)]
    pub fn present_files(
        &self,
        centre: &str,
        files: &[PathBuf],
        cells: Vec<HiveCell>,
        token: Option<String>,
    ) -> Result<(), slint::PlatformError> {
        self.present_files_at(centre, files, cells, token, None)
    }

    /// [`Hive::present_files`] with the pointer position `at` (S-110).
    #[cfg(unix)]
    pub fn present_files_at(
        &self,
        centre: &str,
        files: &[PathBuf],
        cells: Vec<HiveCell>,
        token: Option<String>,
        at: Option<(f64, f64)>,
    ) -> Result<(), slint::PlatformError> {
        self.show(centre, cells, 1, token, None, false, files, at)
    }

    /// Where [`Hive::present_files`] looks for thumbnails (the freedesktop
    /// `thumbnails` folder, see [`thumb::thumbnails_dir`]) and file kinds.
    /// The caller reads its environment; the hive never does.
    #[cfg(unix)]
    pub fn set_preview_source(&self, thumbnails: PathBuf, globs: thumb::Globs) {
        *self.inner.preview_source.borrow_mut() = Some((thumbnails, globs));
    }

    /// Shows an empty two-ring hive that waits for a dragged file (S-014,
    /// `kawaro drop`). When the drag enters, [`Hive::on_drop_files`] gives
    /// the cells; a drop on a cell runs [`Hive::on_choose`], a drop elsewhere,
    /// a `leave`, or 10 s without the drag closes it with
    /// [`Hive::on_dismiss`]. Focus loss does not close it. On the layer path
    /// it probes first (S-021): a pointer enter with no drag, files with no
    /// action, or 10 s with no event close it the same way. On Wayland a
    /// drop receiver is bound to each new hive surface; elsewhere nothing is
    /// received yet.
    pub fn present_drop(
        &self,
        centre: &str,
        token: Option<String>,
    ) -> Result<(), slint::PlatformError> {
        self.present_drop_at(centre, token, None)
    }

    /// [`Hive::present_drop`] with the pointer position `at` in global
    /// logical coordinates (`kawaro drop --at`, S-019 decision 1). The
    /// layer path places the hive there at once instead of waiting for the
    /// first drag position; the window path ignores it.
    pub fn present_drop_at(
        &self,
        centre: &str,
        token: Option<String>,
        at: Option<(f64, f64)>,
    ) -> Result<(), slint::PlatformError> {
        self.show(centre, Vec::new(), 2, token, Some(at), false, &[], None)
    }

    /// [`Hive::present_drop_at`] for a held key (`kawaro drop --hold`,
    /// S-019e), shown when the daemon's long press gate has passed its
    /// threshold. [`Hive::key_released`] closes it, and the drag leaving
    /// it does not (manager decision 3).
    pub fn present_drop_hold(
        &self,
        centre: &str,
        token: Option<String>,
        at: Option<(f64, f64)>,
    ) -> Result<(), slint::PlatformError> {
        self.show(centre, Vec::new(), 2, token, Some(at), true, &[], None)
    }

    /// The held key of [`Hive::present_drop_hold`] was released: a hold
    /// show probing, waiting or over a cell closes with [`Hive::on_dismiss`]
    /// and runs nothing. Any other show ignores it.
    pub fn key_released(&self) {
        // S-136: a release belongs to its own drop session; it never dismisses
        // the normal hive the handoff opened, nor a terminal session.
        if self.inner.terminal.get() || !self.inner.session_is_drop.get() {
            return;
        }
        self.inner.drag(dnd::Event::Release);
    }

    /// Shows `cells` in a hive of at least `min_rings` rings; `drop` is
    /// `Some(at)` for a drop show, and `hold` a drop show of a held key. On
    /// the layer path the hive is laid out again at the pointer once its
    /// position is known (S-019c, S-019d). `place` is the position of a
    /// normal show (S-110).
    #[allow(clippy::too_many_arguments)]
    fn show(
        &self,
        centre: &str,
        cells: Vec<HiveCell>,
        min_rings: i32,
        token: Option<String>,
        drop: Option<Option<(f64, f64)>>,
        hold: bool,
        files: &[PathBuf],
        place: Option<(f64, f64)>,
    ) -> Result<(), slint::PlatformError> {
        let inner = &self.inner;
        // A show that is not the panel clears a panel left from before (S-119).
        inner.end_stage();
        // S-136: the show captures the mode and owns a new session, so a later
        // set_drop_mode or a stale callback cannot change it.
        inner.begin_session(drop.is_some(), inner.drop_mode.get());
        // S-149: the cells of the first page. A show whose outer queue fits
        // in the outer ring keeps today's placement.
        let cells = inner.start_paging(&cells, min_rings);
        #[cfg(windows)]
        let (plan, win_at) = {
            // S-149: the page follows the placement at show time, and the
            // placement is kept, so a page change plans the page at the
            // same place and never reads the cursor again.
            let placement = win_window::placement();
            inner.win.set(Some(placement));
            let page = inner
                .page_cells_at_win(placement)
                .unwrap_or_else(|| cells.clone());
            win_window::plan_at(page, inner.rtl, min_rings, placement)
        };
        #[cfg(all(not(windows), target_os = "linux"))]
        let on_x11 = inner.x11.session.get() == session::Session::X11;
        #[cfg(all(not(windows), target_os = "linux"))]
        let (plan, x11_at) = if on_x11 && drop.is_some() {
            // S-115: a drop hive opens at the root centre, not at the
            // pointer.
            // S-149: the placement of an earlier show is dropped, so a
            // page change never reuses a stale edge placement.
            inner.x11.placement.set(None);
            let root = inner
                .x11
                .source
                .borrow()
                .pointer()
                .map_or(X11_FALLBACK_ROOT, |p| (p.root_w, p.root_h));
            let plan = layout::plan_rings(cells.clone(), inner.rtl, min_rings);
            let size = (plan.width.round() as u32, plan.height.round() as u32);
            let at = x11::drop_placement(drop.flatten().or(place), root, size);
            (plan, Some((at.x, at.y)))
        } else if on_x11 {
            // S-149: the page follows the placement at the pointer, so
            // every action stays reachable near a screen edge. The pointer
            // is read once, so the plan and the page agree.
            let pointer = inner.x11.source.borrow().pointer();
            let cells = inner
                .page_cells_at_pointer(pointer)
                .unwrap_or_else(|| cells.clone());
            inner.x11.placement.set(pointer.map(|p| {
                let clamp = |v: i32, size: u32| v.clamp(0, (size as i32 - 1).max(0));
                (
                    (clamp(p.x, p.root_w) as f32, clamp(p.y, p.root_h) as f32),
                    (p.root_w, p.root_h),
                )
            }));
            let (plan, at) = x11::plan_with(
                &FixedPointer(pointer),
                X11_FALLBACK_ROOT,
                cells,
                inner.rtl,
                min_rings,
                &mut inner.x11.log.borrow_mut(),
                &mut |l| stderr_line(l),
            );
            (plan, Some((at.x, at.y)))
        } else {
            (
                layout::plan_rings(cells.clone(), inner.rtl, min_rings),
                None,
            )
        };
        #[cfg(all(not(windows), not(target_os = "linux")))]
        let plan = layout::plan_rings(cells.clone(), inner.rtl, min_rings);
        if inner.visible() {
            // Hide first so the old surface goes away before the new one.
            let reason = inner.replace();
            #[cfg(target_os = "linux")]
            layer::replaced(reason);
            #[cfg(not(target_os = "linux"))]
            let _ = reason;
        }
        // A token needs a new window adapter, which runs the attributes hook
        // and hands the token to winit (see PENDING_TOKEN). So does a changed
        // surface decision, such as a screen reader turned on or off (S-018
        // AC12): the adapter kind is fixed when the component is built.
        if token.is_some() || inner.on_layer.get() != wants_layer() {
            if let Ok(mut t) = PENDING_TOKEN.lock() {
                *t = token;
            }
            let fresh = build_window(inner.reduced_motion, inner.glass.get());
            if let Ok(mut t) = PENDING_TOKEN.lock() {
                // Never leak a token into another window (the settings window).
                t.take();
            }
            *inner.ui.borrow_mut() = fresh?;
            inner.on_layer.set(built_on_layer());
            inner.builds.set(inner.builds.get() + 1);
            wire(inner);
        }
        inner.apply(centre, plan);
        #[cfg(unix)]
        inner.set_preview(centre, files);
        #[cfg(not(unix))]
        let _ = files;
        let (at, drop) = (drop.flatten().or(place), drop.is_some());
        // On the layer path a drop show probes for a file drag (S-021).
        let layer = inner.on_layer.get();
        inner
            .machine
            .borrow_mut()
            .handle(dnd::Event::Show { drop, hold, layer }, Instant::now());
        #[cfg(target_os = "linux")]
        layer::set_show(layer::ShowRequest {
            cells,
            rtl: inner.rtl,
            min_rings,
            drop,
            at,
            clear: drop && inner.session_mode.get() == DropMode::ChooseDuringDrag,
        });
        #[cfg(not(target_os = "linux"))]
        let _ = (cells, at);
        SHOWN.with(|h| *h.borrow_mut() = Rc::downgrade(inner));
        if drop {
            DROP_HIVE.with(|h| *h.borrow_mut() = Rc::downgrade(inner));
            ATTACH_PENDING.with(|c| c.set(true));
            let w = Rc::downgrade(inner);
            inner.ticker.start(
                slint::TimerMode::Repeated,
                Duration::from_millis(250),
                move || {
                    if let Some(i) = w.upgrade() {
                        i.drag(dnd::Event::Tick);
                    }
                },
            );
        }

        let ui = inner.ui.borrow();
        ui.set_highlight(-1);
        WAS_FOCUSED.with(|c| c.set(false));
        // The layer adapter prints its own line with its first frame.
        let size = (!inner.on_layer.get()).then(|| (ui.get_win_w(), ui.get_win_h()));
        WINDOW_REPORT.with(|c| c.set(size));
        // A probing show opens at its reveal, in `Inner::drag` (S-022).
        let probing = inner.machine.borrow().state() == dnd::State::Probing;
        ui.set_opened(false);
        // A show cancels any close still animating (S-017c AC8).
        ui.set_closing(false);
        #[cfg(windows)]
        ui.window().set_position(win_at);
        #[cfg(target_os = "linux")]
        {
            inner.x11.position.set(x11_at);
            X11_PLACE.with(|p| *p.borrow_mut() = x11_at.map(x11::PlaceCheck::new));
            X11_TOP.with(|c| c.set(on_x11 && x11::window_spec_for(drop).always_on_top));
            ui.set_x11_plate(x11_at.is_some());
            if let Some((x, y)) = x11_at {
                ui.window().set_position(slint::PhysicalPosition::new(x, y));
            }
            if on_x11 {
                let mut previous = inner.x11.line.borrow_mut();
                let line = x11::session_choice_line(session::Session::X11);
                if let Some(next) = line.and_then(|l| overlay::next_line(previous.as_deref(), &l)) {
                    stderr_line(&next);
                    *previous = Some(next);
                }
            }
        }
        ui.show()?;
        #[cfg(windows)]
        win_window::square_corners(ui.window());
        if !probing {
            inner.open();
        }
        Ok(())
    }

    /// Replaces the session read from the environment and where X11 reads
    /// the pointer (S-113).
    #[cfg(target_os = "linux")]
    #[doc(hidden)]
    pub fn set_session(&self, session: session::Session, source: Box<dyn x11::PointerSource>) {
        self.inner.x11.session.set(session);
        *self.inner.x11.source.borrow_mut() = source;
    }

    /// The window position of the last show on X11, `None` after a show on
    /// any other session (S-113).
    #[cfg(target_os = "linux")]
    #[doc(hidden)]
    pub fn x11_position(&self) -> Option<(i32, i32)> {
        self.inner.x11.position.get()
    }

    /// The surface line of the last show on X11 from its planned position,
    /// `None` after a show on any other session (S-116).
    #[cfg(target_os = "linux")]
    #[doc(hidden)]
    pub fn x11_surface_line(&self) -> Option<String> {
        let (x, y) = self.inner.x11.position.get()?;
        let ui = self.inner.ui.borrow();
        Some(x11::surface_line(
            x,
            y,
            ui.get_win_w().round() as u32,
            ui.get_win_h().round() as u32,
        ))
    }

    /// The native handle of the shown hive window, for the foreground call.
    #[cfg(windows)]
    pub fn hwnd(&self) -> Option<isize> {
        win_window::hwnd(self.inner.ui.borrow().window())
    }

    /// Hides the hive without firing any callback.
    /// Closes the hive (S-136): a public close retires the session first, so
    /// a queued stage reset, receiver note or layer closure from it cannot act
    /// on a hidden window. The show path keeps Inner::close raw, because a
    /// replace is followed by begin_session.
    pub fn close(&self) {
        self.inner.terminal.set(true);
        crate::set_session_generation(next_session_generation());
        self.inner.close();
    }

    /// Shows the stage 2 panel of `state` in place of the cells (S-119). The
    /// window keeps the two-ring size, so no new window opens and the focus
    /// is not touched; a normal show clears the panel again.
    pub fn present_options(
        &self,
        cells: Vec<HiveCell>,
        state: Rc<stage_two::StageTwoState>,
    ) -> Result<(), slint::PlatformError> {
        // Legacy callers may start hidden. A visible parent must never be
        // shown, placed, activated or assigned a new session for Customize.
        if !self.inner.visible() {
            let title = state.title();
            self.show(&title, cells, 2, None, None, false, &[], None)?;
        }
        self.inner.open_stage(state);
        Ok(())
    }

    /// The owner of current panel deliveries, separate from hive ownership.
    pub fn stage_stamp(&self) -> (u64, u64) {
        (self.inner.session.get(), self.inner.panel_generation.get())
    }

    /// Named live item bounds and glyph measurements for candidate review.
    #[cfg(all(feature = "testing-hooks", target_os = "linux"))]
    #[doc(hidden)]
    pub fn stage_geometry(&self) -> Vec<(String, Rect, (f32, f32))> {
        stage_geometry(self)
    }

    /// The real generated root for native control observations.
    #[cfg(feature = "testing-hooks")]
    #[doc(hidden)]
    pub fn testing_window(&self) -> HiveWindow {
        self.inner.ui.borrow().clone_strong()
    }

    /// Called with the action id when the Customize pill (or Shift+Return) is
    /// used on a customizable cell; the daemon opens the panel.
    pub fn on_customize(&self, f: impl Fn(String) + 'static) {
        *self.inner.on_customize.borrow_mut() = Some(Rc::new(f));
    }

    /// The injected service for named user presets (S-143-C). The daemon
    /// maps typed requests to its one store worker and rechecks every
    /// command against the current registry. Without a provider the panel
    /// omits the saved controls and keeps its existing behavior.
    pub fn set_preset_service(&self, service: Arc<dyn saved_presets::PresetService>) {
        *self.inner.preset_service.borrow_mut() = Some(service);
    }

    /// Called with the action id and the resolved params when the panel's Run
    /// is used. The hive is already closed.
    pub fn on_options_run(&self, f: impl Fn(String, toml::Table) + 'static) {
        *self.inner.on_options_run.borrow_mut() = Some(Rc::new(f));
    }

    /// Called when the panel's Back is used (or Escape); the hive is closed.
    pub fn on_options_cancel(&self, f: impl Fn() + 'static) {
        *self.inner.on_options_cancel.borrow_mut() = Some(Rc::new(f));
    }

    /// Called with the action id after a cell is chosen; the hive is already
    /// closed.
    pub fn on_choose(&self, f: impl Fn(String) + 'static) {
        *self.inner.on_choose.borrow_mut() = Some(Rc::new(f));
    }

    /// The engine that answers the preview requests of the panel (S-142).
    ///
    /// The hive owns the scheduler and its one worker thread; the provider
    /// is the engine side of the contract, and the daemon injects it. A hive
    /// without a provider keeps the legacy source draft and never asks an
    /// engine.
    pub fn set_preview_provider(&self, provider: SharedPreviewProvider) {
        self.inner.scheduler.set_provider(provider);
    }

    /// Called after Esc, focus loss, a click in a gap or on the centre, or a
    /// close request from the compositor; the hive is already closed.
    pub fn on_dismiss(&self, f: impl Fn() + 'static) {
        *self.inner.on_dismiss.borrow_mut() = Some(Rc::new(f));
    }

    /// Called on the event loop thread when a drag enters the drop hive,
    /// with its local files (maybe none). Returns the centre text and the
    /// cells for them; no cells refuses the drop.
    /// S-135: the drag flow from config, set before a drop show.
    pub fn set_drop_mode(&self, mode: DropMode) {
        self.inner.drop_mode.set(mode);
    }

    /// S-136: the mode the shown session captured at show time, for the
    /// daemon test; the mutable candidate is set_drop_mode's value.
    #[cfg(feature = "testing-hooks")]
    #[doc(hidden)]
    pub fn drop_mode(&self) -> DropMode {
        self.inner.session_mode.get()
    }

    /// S-136 test feeder: the production enter path, as the receiver note
    /// would run it (drop_files then drag), not a direct callback.
    #[cfg(feature = "testing-hooks")]
    #[doc(hidden)]
    pub fn feed_enter(&self, files: Vec<PathBuf>) {
        let event = self.inner.drop_files(files);
        self.inner.drag(event);
    }

    /// S-136 test feeder: the production drop path through the shared table.
    #[cfg(feature = "testing-hooks")]
    #[doc(hidden)]
    pub fn feed_drop(&self, cell: Option<usize>) {
        self.inner.drag(dnd::Event::Motion(cell));
        self.inner.drag(dnd::Event::Drop);
    }

    /// S-136 test feeder: the production leave path, for stale sessions.
    #[cfg(feature = "testing-hooks")]
    #[doc(hidden)]
    pub fn feed_leave(&self) {
        self.inner.drag(dnd::Event::Leave);
    }

    /// S-135: the drop-first drop, with the files and the last drag point.
    pub fn on_drop_first(&self, f: impl Fn(Vec<PathBuf>, Option<(f64, f64)>) + 'static) {
        *self.inner.on_drop_first.borrow_mut() = Some(Rc::new(f));
    }

    /// Closes the shown hive at once, for the drop-first transition.
    /// Hides the hive at once (S-136), no animation and no dismissal callback,
    /// as the drop-first handoff needs; a queued stage reset cannot revive it.
    pub fn dismiss_now(&self) {
        self.inner.terminal.set(true);
        self.inner.close();
    }

    pub fn on_drop_files(&self, f: impl Fn(Vec<PathBuf>) -> (String, Vec<HiveCell>) + 'static) {
        *self.inner.on_drop_files.borrow_mut() = Some(Rc::new(f));
    }

    /// Snapshot hook: highlights a cell as if hovered (-1 for none).
    #[doc(hidden)]
    pub fn set_highlight(&self, index: i32) {
        self.inner.ui.borrow().set_highlight(index);
    }

    /// Sets the reason line and the suggestion under the centre (S-108),
    /// each its own element, drawn only while its text is not empty. Every
    /// `present*` clears both.
    /// The stage 2 panel's current error line (S-119): the text the panel
    /// shows in the danger colour when the values do not resolve, empty when
    /// they do. A seam for tests and for a caller that wants the reason.
    pub fn stage_error(&self) -> String {
        self.inner.ui.borrow().get_stage_error().to_string()
    }

    /// Drives one panel option change exactly as a control does (S-119), so a
    /// test can read stage_error and the readout without a pointer.
    #[doc(hidden)]
    pub fn set_option(&self, index: i32, numeric: f32, text: &str) {
        self.inner.set_option(index, numeric, text);
    }

    pub fn set_notes(&self, message: &str, suggestion: Option<&str>) {
        let ui = self.inner.ui.borrow();
        ui.set_centre_message(message.into());
        ui.set_centre_suggestion(suggestion.unwrap_or_default().into());
    }

    /// The centre of the cell `id` in the window, if it exists.
    #[cfg(feature = "testing-hooks")]
    fn cell_centre(&self, id: &str) -> Option<slint::LogicalPosition> {
        let plan = self.inner.plan.borrow();
        let c = plan.as_ref()?.cells.iter().find(|c| c.cell.id == id)?;
        Some(slint::LogicalPosition::new(c.x, c.y))
    }

    /// Test hook: a real pointer press and release on the cell `id`.
    #[cfg(feature = "testing-hooks")]
    #[doc(hidden)]
    pub fn click_cell(&self, id: &str) -> bool {
        use slint::platform::{PointerEventButton, WindowEvent};
        let Some(position) = self.cell_centre(id) else {
            return false;
        };
        let ui = self.inner.ui.borrow().clone_strong();
        let w = ui.window();
        w.dispatch_event(WindowEvent::PointerMoved { position });
        w.dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
        w.dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
        true
    }

    /// Test hook: the pointer on the cell `id`, then the Return key.
    #[cfg(feature = "testing-hooks")]
    #[doc(hidden)]
    pub fn return_on_cell(&self, id: &str) -> bool {
        use slint::platform::{Key, WindowEvent};
        let Some(position) = self.cell_centre(id) else {
            return false;
        };
        let ui = self.inner.ui.borrow().clone_strong();
        let w = ui.window();
        w.dispatch_event(WindowEvent::PointerMoved { position });
        let text: slint::SharedString = Key::Return.into();
        w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        w.dispatch_event(WindowEvent::KeyReleased { text });
        true
    }

    /// The glass surfaces of S-017 AC13: cells and stacks `glass-2`, the
    /// centre `glass-3`, only over a compositor blur. The daemon drives it
    /// from the blur capability (S-017d); `KAWARO_GLASS` forces it at build.
    pub fn set_glass(&self, glass: bool) {
        self.inner.glass.set(glass);
        self.inner.ui.borrow().set_glass(glass);
    }

    /// Snapshot hook: renders the current window content.
    #[doc(hidden)]
    pub fn take_snapshot(
        &self,
    ) -> Result<slint::SharedPixelBuffer<slint::Rgba8Pixel>, slint::PlatformError> {
        self.inner.ui.borrow().window().take_snapshot()
    }
}

/// A new hive component with the theme overrides applied. Creating it
/// creates its window adapter, which runs the attributes hook.
fn build_window(reduced_motion: bool, glass: bool) -> Result<HiveWindow, slint::PlatformError> {
    // Every hive build goes through the surface decision (S-018 AC5).
    #[cfg(target_os = "linux")]
    platform::building_hive(true);
    #[cfg(windows)]
    win_window::set_building(true);
    let ui = HiveWindow::new();
    #[cfg(windows)]
    win_window::set_building(false);
    #[cfg(target_os = "linux")]
    platform::building_hive(false);
    let ui = ui?;
    let tokens = ui.global::<Tokens>();
    if let Some(dark) = forced_dark(std::env::var("KAWARO_COLOR_SCHEME").ok().as_deref()) {
        tokens.set_dark(dark);
        // Material controls and hive surfaces must share the forced scheme.
        ui.global::<Palette>().set_color_scheme(if dark {
            slint::language::ColorScheme::Dark
        } else {
            slint::language::ColorScheme::Light
        });
    }
    tokens.set_reduced_motion(reduced_motion);
    ui.set_glass(glass);
    Ok(ui)
}

/// The next hive build goes on the overlay.
fn wants_layer() -> bool {
    #[cfg(target_os = "linux")]
    return layer::wanted();
    #[cfg(not(target_os = "linux"))]
    false
}

/// The last hive build got the overlay adapter.
fn built_on_layer() -> bool {
    #[cfg(target_os = "linux")]
    return platform::last_hive_on_layer();
    #[cfg(not(target_os = "linux"))]
    false
}

/// `KAWARO_COLOR_SCHEME` as a forced dark flag; `None` follows the system.
fn forced_dark(scheme: Option<&str>) -> Option<bool> {
    match scheme {
        Some("light") => Some(false),
        Some("dark") => Some(true),
        _ => None,
    }
}

/// Connects the current component's callbacks to `inner` and marks its
/// window as the hive's for the focus watcher.
fn wire(inner: &Rc<Inner>) {
    let ui = inner.ui.borrow();
    HIVE_WINDOW.with(|c| c.set(window_key(ui.window())));

    let w = Rc::downgrade(inner);
    ui.on_pick(move |x, y| {
        w.upgrade()
            .and_then(|i| i.plan.borrow().as_ref().map(|p| p.pick(x, y)))
            .unwrap_or(-1)
    });
    let w = Rc::downgrade(inner);
    ui.on_navigate(move |current, code| {
        let Some(i) = w.upgrade() else { return -1 };
        let count = i.ui.borrow().get_cells().row_count();
        match Nav::from_code(code) {
            Some(nav) => layout::step(current, nav, count, i.rtl),
            None => current,
        }
    });
    let w = Rc::downgrade(inner);
    ui.on_choose(move |index| {
        if let Some(i) = w.upgrade() {
            i.choose(index);
        }
    });
    // S-149: PageDown and PageUp move through the pages of the outer ring.
    let w = Rc::downgrade(inner);
    ui.on_change_page(move |delta| {
        if let Some(i) = w.upgrade() {
            i.change_page(delta, false);
        }
    });
    let w = Rc::downgrade(inner);
    ui.on_customize(move |index| {
        let Some(i) = w.upgrade() else { return };
        if i.terminal.get() {
            return;
        }
        let id = i
            .plan
            .borrow()
            .as_ref()
            .and_then(|p| p.cells.get(usize::try_from(index).unwrap_or(usize::MAX)))
            .map(|c| c.cell.id.clone());
        // S-149: the More cell is a control of the hive, it never opens the
        // customization panel of an action.
        if let Some(id) = id
            && !is_more_id(&id)
            && let Some(f) = i.on_customize.borrow().clone()
        {
            f(id);
        }
    });
    let w = Rc::downgrade(inner);
    ui.on_option_changed(move |index, numeric, text| {
        let Some(i) = w.upgrade() else { return };
        let stamp = (i.session.get(), i.panel_generation.get());
        dispatch_stage_update(&w, stamp, |_| i.set_option(index, numeric, text.as_str()));
    });
    let w = Rc::downgrade(inner);
    ui.on_option_edited(move |index, text| {
        let Some(i) = w.upgrade() else { return };
        let stamp = (i.session.get(), i.panel_generation.get());
        dispatch_stage_update(&w, stamp, |ui| {
            let Some(stage) = i.stage.borrow().clone() else {
                return;
            };
            stage.set_draft(index, text.as_str());
            ui.set_stage_error(
                stage
                    .resolved()
                    .err()
                    .map(|e| e.to_string())
                    .unwrap_or_default()
                    .into(),
            );
            ui.set_stage_readout(stage.readout().as_str().into());
        });
    });
    let w = Rc::downgrade(inner);
    ui.on_preset_picked(move |index| {
        let Some(i) = w.upgrade() else { return };
        let stage = i.stage.borrow().clone();
        if let Some(stage) = stage {
            stage.apply_preset(index);
            i.reopen_stage();
        }
    });
    // S-143-C: the named preset controls of the panel. Every one of them
    // asks the injected service, and the panel never waits for it.
    let w = Rc::downgrade(inner);
    ui.on_preset_name_edited(move |text| {
        let Some(i) = w.upgrade() else { return };
        let (session, panel) = (i.session.get(), i.panel_generation.get());
        dispatch_stage_update(&w, (session, panel), |_| {
            let Some(stage) = i.stage.borrow().clone() else {
                return;
            };
            stage.set_preset_name(text.as_str());
        });
    });
    let w = Rc::downgrade(inner);
    ui.on_preset_save(move || {
        let Some(i) = w.upgrade() else { return };
        let (session, panel) = (i.session.get(), i.panel_generation.get());
        dispatch_stage_update(&w, (session, panel), |_| {
            let Some(stage) = i.stage.borrow().clone() else {
                return;
            };
            stage.save_current_preset(session, panel);
        });
    });
    let w = Rc::downgrade(inner);
    ui.on_preset_select(move |id| {
        let Some(i) = w.upgrade() else { return };
        let (session, panel) = (i.session.get(), i.panel_generation.get());
        dispatch_stage_update(&w, (session, panel), |_| {
            let Some(stage) = i.stage.borrow().clone() else {
                return;
            };
            stage.select_preset(id.as_str());
        });
    });
    let w = Rc::downgrade(inner);
    ui.on_preset_apply(move |id| {
        let Some(i) = w.upgrade() else { return };
        let (session, panel) = (i.session.get(), i.panel_generation.get());
        dispatch_stage_update(&w, (session, panel), |_| {
            let Some(stage) = i.stage.borrow().clone() else {
                return;
            };
            stage.apply_named_preset(session, panel, id.as_str());
        });
    });
    let w = Rc::downgrade(inner);
    ui.on_preset_rename(move |id| {
        let Some(i) = w.upgrade() else { return };
        let (session, panel) = (i.session.get(), i.panel_generation.get());
        dispatch_stage_update(&w, (session, panel), |_| {
            let Some(stage) = i.stage.borrow().clone() else {
                return;
            };
            let name = stage.preset_name();
            stage.rename_preset(session, panel, id.as_str(), &name);
        });
    });
    let w = Rc::downgrade(inner);
    ui.on_preset_delete(move |id| {
        let Some(i) = w.upgrade() else { return };
        let (session, panel) = (i.session.get(), i.panel_generation.get());
        dispatch_stage_update(&w, (session, panel), |_| {
            let Some(stage) = i.stage.borrow().clone() else {
                return;
            };
            // The first click only arms the confirmation.
            stage.delete_preset(session, panel, id.as_str());
        });
    });
    let w = Rc::downgrade(inner);
    ui.on_preset_review(move |id| {
        let Some(i) = w.upgrade() else { return };
        let (session, panel) = (i.session.get(), i.panel_generation.get());
        dispatch_stage_update(&w, (session, panel), |_| {
            let Some(stage) = i.stage.borrow().clone() else {
                return;
            };
            stage.review_preset(session, panel, id.as_str());
        });
    });
    let w = Rc::downgrade(inner);
    ui.on_stage_reset(move || {
        let Some(i) = w.upgrade() else { return };
        let stamp = (i.session.get(), i.panel_generation.get());
        let stage = i.stage.borrow().clone();
        dispatch_stage_update(&w, stamp, |_| {
            if let Some(stage) = stage {
                stage.reset();
            }
        });
        i.reopen_stage();
    });
    let w = Rc::downgrade(inner);
    ui.on_stage_run(move || {
        let Some(i) = w.upgrade() else { return };
        if i.terminal.get() {
            return;
        }
        let Some(stage) = i.stage.borrow().clone() else {
            return;
        };
        let params = match stage.resolved() {
            Ok(params) => params,
            Err(error) => {
                // Keep the panel open and say what is wrong with the values.
                i.ui.borrow().set_stage_error(error.to_string().into());
                return;
            }
        };
        let id = stage.action_id().to_string();
        // S-136: terminal before the submit callback runs.
        i.terminal.set(true);
        i.close();
        if let Some(f) = i.on_options_run.borrow().clone() {
            f(id, params);
        }
    });
    let w = Rc::downgrade(inner);
    ui.on_stage_cancel(move || {
        let Some(i) = w.upgrade() else { return };
        if i.terminal.get() {
            return;
        }
        i.end_stage();
        {
            let ui = i.ui.borrow();
            ui.set_retain_highlight(true);
            ui.set_highlight(ui.get_return_highlight());
            ui.invoke_focus_hive();
        }
        if let Some(f) = i.on_options_cancel.borrow().clone() {
            f();
        }
    });
    // S-142: the explicit encoded control of the panel. It asks for the
    // encoded result once; nothing starts it on its own.
    let w = Rc::downgrade(inner);
    ui.on_stage_encode(move || {
        let Some(i) = w.upgrade() else { return };
        if i.terminal.get() {
            return;
        }
        let stamp = (i.session.get(), i.panel_generation.get());
        dispatch_stage_update(&w, stamp, |_| {
            let stage = i.stage.borrow().clone();
            if let Some(stage) = stage {
                stage.request_encoded();
            }
        });
    });
    let w = Rc::downgrade(inner);
    ui.on_dismiss(move || dismiss_weak(&w));
    let w = Rc::downgrade(inner);
    ui.window().on_close_requested(move || {
        dismiss_weak(&w);
        // The close animation keeps the surface for `Tokens.hive-close`;
        // its timer hides the window (S-017c AC8).
        slint::CloseRequestResponse::KeepWindowShown
    });
}

/// Deliver a real panel update only while both its session and instance own
/// the live stage. All asynchronous panel delivery uses this gate.
fn dispatch_stage_update(w: &Weak<Inner>, stamp: (u64, u64), update: impl FnOnce(&HiveWindow)) {
    let Some(inner) = w.upgrade() else { return };
    if inner.terminal.get()
        || inner.stage.borrow().is_none()
        || stamp != (inner.session.get(), inner.panel_generation.get())
    {
        return;
    }
    update(&inner.ui.borrow());
}

/// Puts one preview update into the panel (S-142).
///
/// The picture, its label, the byte count of an encoded result and the typed
/// status of a failure are four separate fields, so the panel never shows a
/// byte count for a draft and never shows a picture without its label.
fn apply_preview(ui: &HiveWindow, update: &stage_two::PreviewUpdate, lang: Lang) {
    let image = update
        .image
        .clone()
        .map(slint::Image::from_rgba8)
        .unwrap_or_default();
    ui.set_stage_preview_image(image);
    ui.set_stage_preview_label(update.label.as_str().into());
    ui.set_stage_preview_bytes(stage_two::preview_bytes(lang, update.bytes).as_str().into());
    ui.set_stage_preview_status(
        update
            .failure
            .map(|failure| stage_two::preview_status(lang, failure))
            .unwrap_or_default()
            .into(),
    );
}

/// Puts one named preset update into the panel (S-143-C).
///
/// The rows live in the panel's own model, so only the fields the panel
/// reads as text or as a state are set here. The name is only written back
/// when it changed, so the caret of the name field stays where the user
/// left it.
fn apply_preset_update(ui: &HiveWindow, update: &stage_two::PresetUpdate) {
    ui.set_stage_named_presets_available(update.available);
    ui.set_stage_preset_status(update.status.as_str().into());
    ui.set_stage_preset_pending(update.pending);
    ui.set_stage_preset_read_only(update.read_only);
    ui.set_stage_preset_can_save(update.can_save);
    if ui.get_stage_preset_name().as_str() != update.name {
        ui.set_stage_preset_name(update.name.as_str().into());
    }
}

/// Observe actual named panel items and renderer-shaped wrapped text.
#[cfg(all(feature = "testing-hooks", target_os = "linux"))]
fn stage_geometry(hive: &Hive) -> Vec<(String, Rect, (f32, f32))> {
    use i_slint_backend_testing::ElementHandle;
    use shell::probe::{by_id, elements_by_id, glyphs, id_is, rect};
    let ui = hive.inner.ui.borrow();
    let glyphs = glyphs(&*ui);
    let mut out = Vec::new();
    let mut add = |name: String, e: ElementHandle, text: bool| {
        let bounds = rect(&e);
        let extent = if text {
            let label = e.accessible_label().unwrap_or_default();
            glyphs
                .iter()
                .find(|(value, r, _)| {
                    value == label.as_str()
                        && (r.x - bounds.x).abs() < 1.
                        && (r.y - bounds.y).abs() < 1.
                })
                .map(|(_, _, size)| *size)
                .expect("actual stage Text glyph metrics")
        } else {
            (0., 0.)
        };
        out.push((name, bounds, extent));
    };
    for (id, name, text) in [
        ("options", "viewport", false),
        (
            if hive.inner.rtl {
                "stage-footer-ar"
            } else {
                "stage-footer-en"
            },
            "footer",
            false,
        ),
        ("readout", "readout", true),
        ("stage-error-text", "error", true),
    ] {
        if let Some(e) = by_id(&*ui, id) {
            add(name.into(), e, text);
        }
    }
    let rows = elements_by_id(&*ui, "row");
    for (i, row) in rows.into_iter().enumerate() {
        let Some(option) = ui.get_stage_options().row_data(i) else {
            continue;
        };
        add(format!("row:{}", option.id), row.clone(), false);
        if let Some(label) = row
            .query_descendants()
            .match_predicate(|e| id_is(e, "label"))
            .find_first()
        {
            add(format!("label:{}", option.id), label, true);
        }
        for id in [
            "number-control",
            "text-control",
            "bool-control",
            "enum-control",
        ] {
            if let Some(control) = row
                .query_descendants()
                .match_predicate(move |e| id_is(e, id))
                .find_first()
            {
                add(format!("control:{}", option.id), control, false);
            }
        }
    }
    out
}

fn dismiss_weak(w: &Weak<Inner>) {
    if let Some(i) = w.upgrade() {
        i.dismiss();
    }
}

#[cfg(test)]
mod anchor_tests;
#[cfg(test)]
pub(crate) mod test_env {
    //! `KAWARO_*` variables are process wide while the tests run on many
    //! threads. Every `Hive::new` holds [`hold`], and the tests that set a
    //! variable around a build hold it across the whole dance, so no build
    //! can observe another test's environment.
    use crate::Lang;
    use std::sync::{Mutex, MutexGuard};

    static LOCK: Mutex<()> = Mutex::new(());

    pub fn hold() -> MutexGuard<'static, ()> {
        LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Builds a hive with `vars` set, then removes them again.
    pub fn build(vars: &[(&str, &str)], lang: Lang) -> crate::Hive {
        let _g = hold();
        for (k, v) in vars {
            // SAFETY: the lock keeps every other build out of this window.
            unsafe { std::env::set_var(k, v) };
        }
        let hive = crate::Hive::new(lang);
        for (k, _) in vars {
            // SAFETY: as above.
            unsafe { std::env::remove_var(k) };
        }
        hive.unwrap()
    }
}
#[cfg(all(test, target_os = "linux"))]
mod drop_hive_tests;
#[cfg(test)]
mod drop_tests;
#[cfg(test)]
mod drop_track_tests;
#[cfg(all(test, target_os = "linux"))]
mod layer_keyboard_tests;
#[cfg(test)]
mod monitor_tests;
#[cfg(test)]
mod s017_motion_tests;
#[cfg(test)]
mod s067_drop_track_tests;
#[cfg(test)]
mod s074_tests;
#[cfg(test)]
mod s084_trigger_tests;
#[cfg(test)]
mod s105_tests;
#[cfg(test)]
mod s108_tests;
#[cfg(test)]
mod s108b_tests;
#[cfg(test)]
mod s110_tests;
#[cfg(all(test, target_os = "linux"))]
mod s113_tests;
#[cfg(all(test, target_os = "linux"))]
mod s115_tests;
#[cfg(test)]
#[cfg(all(test, target_os = "linux"))]
mod s116_tests;
#[cfg(test)]
mod s136_tests;
#[cfg(test)]
mod s139_tests;
#[cfg(all(test, target_os = "linux"))]
mod s162_buffer_pool_tests;
#[cfg(test)]
mod ui_tests;
