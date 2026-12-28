#![cfg_attr(windows, windows_subsystem = "windows")]
//! `kawarod`: the Kawaro background service. Owns the hive window, the
//! job queue, the tray icon and the socket in `$XDG_RUNTIME_DIR`.

mod args;
// Only the Windows shell glue pushes through it; its tests run everywhere.
#[cfg_attr(not(windows), allow(dead_code))]
mod batch;
#[cfg_attr(not(windows), allow(dead_code))]
mod foreground_logic;
mod jobs;
#[cfg(windows)]
mod logfile;
mod notify;
mod notify_logic;
mod plan;
// Only the D-Bus side (portal_bus) uses it, and that is Unix only.
#[cfg_attr(not(unix), allow(dead_code))]
mod portal;
#[cfg(unix)]
mod portal_bus;
mod presets;
mod progress;
mod registration;
mod server;
mod settings_focus;
#[cfg(windows)]
mod shell;
#[cfg(unix)]
mod shortcut_mode;
// Its tests run everywhere; only the Windows shell uses it.
#[cfg_attr(not(windows), allow(dead_code))]
mod shell_logic;
#[cfg(windows)]
mod shell_open;
mod state;
// The tray menu text is used by the Windows tray from S-046 on.
mod reopen;
mod reopen_logic;
#[cfg_attr(windows, allow(dead_code))]
mod text;
mod tray;
mod ui;
mod update;
mod update_sys;
mod watch;
mod welcome_transition;

#[cfg(test)]
mod args_tests;
#[cfg(test)]
mod batch_tests;
#[cfg(test)]
mod portal_tests;
#[cfg(test)]
mod s049_notify_tests;
#[cfg(test)]
mod s067_tests;
#[cfg(test)]
mod s084_drag_tests;
#[cfg(test)]
mod s087_welcome_tests;
#[cfg(test)]
mod s094b_tests;
#[cfg(test)]
mod s096_tests;
#[cfg(test)]
mod s108_tests;
#[cfg(test)]
mod s108b_tests;
#[cfg(test)]
mod s109_tests;
#[cfg(test)]
mod s110_tests;
#[cfg(test)]
mod s143b_tests;
#[cfg(test)]
mod s161_tests;
#[cfg(test)]
mod server_tests;
#[cfg(test)]
mod shell_logic_tests;
#[cfg(test)]
mod update_tests;

use state::lock;

use kawaro_core::config::Config;
use kawaro_core::ipc::Request;
use kawaro_core::queue::Queue;
use kawaro_core::transport::{self, Bound, Listener};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Instant;

fn workers() -> usize {
    std::thread::available_parallelism()
        .map(|n| (n.get() / 2).max(1))
        .unwrap_or(1)
}

/// One `kawarod: <what> after <ms> ms` startup timing line (S-161).
fn timing_line(what: &str, started: Instant) -> String {
    timing_line_ms(what, started.elapsed().as_millis())
}

/// The text of a timing line from a millisecond count, pure so the tests
/// can bound it: `Instant` is monotonic and the count is only printed, so
/// a slow clock can make the number larger, never panic.
fn timing_line_ms(what: &str, ms: u128) -> String {
    format!("kawarod: {what} after {ms} ms")
}

/// S-161: the real engine probes and the OCR warmups on one background
/// thread, so the startup path never waits for a child. After the probes
/// the corrected availability is published through the same refresh a
/// config reload uses (`State::reload` recomputes `available` the same
/// way), and the daemon logs how long the probes took.
fn warm_probes(state: state::Shared, engines: Vec<Arc<dyn kawaro_core::Engine>>, started: Instant) {
    let _ = std::thread::Builder::new()
        .name(String::from("kawaro-probes"))
        .spawn(move || {
            // Every engine answers for itself: FFmpeg runs its encoder
            // children here, the other engines only look their programs up.
            // The results land in the engine caches, so the publish below
            // runs no child a second time.
            for engine in &engines {
                let _ = engine.available();
            }
            // S-145 and S-151: the OCR language and the OCRmyPDF version
            // warmups keep their own threads; they start here so the first
            // hive show already has their answers.
            kawaro_engines::ocr::OcrEngine::default().warm_language_probe();
            kawaro_engines::ocrmypdf::OcrmypdfEngine::default().warm_version_probe();
            lock(&state).publish_probe_results();
            eprintln!("{}", timing_line("probes done", started));
        });
    // A thread that cannot start leaves the cheap answer standing; the
    // next reload corrects it.
}

fn main() -> ExitCode {
    // S-161: both timing lines measure from here.
    let started = Instant::now();
    #[cfg(windows)]
    log_to_file();
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mode = match args::parse(&argv) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let endpoint = transport::endpoint();
    // `open` and `settings` talk to a running service when there is one
    // (S-046 AC6, S-086 AC1).
    let (open_files, open_settings) = match mode {
        args::Mode::Open(files) => {
            if let Some(code) = send_open(&endpoint, &files) {
                return code;
            }
            (
                Some(files.into_iter().map(PathBuf::from).collect::<Vec<_>>()),
                false,
            )
        }
        args::Mode::Settings => {
            if let Some(code) = send_settings(&endpoint) {
                return code;
            }
            (None, true)
        }
        args::Mode::Daemon => (None, false),
    };
    // A daemon the updater started waits for the old one to free the socket.
    let bound =
        update_sys::wait_for_old_daemon(Listener::bind(&endpoint), || Listener::bind(&endpoint));
    let listener = match bound {
        Ok(Bound::Listening(l)) => l,
        Ok(Bound::AlreadyRunning) => {
            eprintln!("kawarod: already running");
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("kawarod: cannot listen on {endpoint}: {e}");
            return ExitCode::FAILURE;
        }
    };
    // Removes the socket file on every return below.
    let _cleanup = listener.cleanup();
    // S-085 D3: the bilingual Start shortcut and app name on Windows, best
    // effort; a no-op elsewhere.
    kawaro_core::identity::sync();
    // S-106 D2: old downloads and helper copies.
    update_sys::cleanup_at_start();

    let (config, warning) = Config::load();
    if let Some(w) = warning {
        eprintln!("kawarod: settings: {w}");
    }
    let lang = config.lang();
    let engines = kawaro_engines::all();
    let (ev_tx, ev_rx) = mpsc::channel();
    let queue = Arc::new(Queue::new(engines.clone(), workers(), ev_tx));
    // S-161: the startup availability is the cheap lookup only, so the
    // socket answers before any child probe runs.
    let state: state::Shared = Arc::new(Mutex::new(state::State::new(config, &engines)));
    if let Err(e) = kawaro_ui::init() {
        eprintln!("kawarod: no display: {e}");
        return ExitCode::FAILURE;
    }
    // Matches the desktop file, so compositors, window rules and portals
    // can tell Kawaro windows apart from any other.
    if let Err(e) = slint::set_xdg_app_id("io.github.m7mmad_omar.Kawaro") {
        eprintln!("kawarod: app id: {e}");
    }
    // S-161: the listener answers before the probes. A request that needs
    // the hive waits for it on the event loop, which starts after the
    // windows are built below.
    {
        let (state, queue) = (state.clone(), queue.clone());
        std::thread::spawn(move || server::serve(listener, state, queue));
    }
    eprintln!("{}", timing_line("accepting", started));
    // S-161: the real probes on one background thread; they publish their
    // correction through the same availability refresh a config reload
    // uses.
    warm_probes(state.clone(), engines.clone(), started);

    let theme = lock(&state).config.theme;
    if let Err(e) = ui::build(lang, theme, &state, &queue) {
        eprintln!("kawarod: cannot create the windows: {e}");
        return ExitCode::FAILURE;
    }

    let tray = tray::start(lang, queue.clone(), state.clone());
    {
        let state = state.clone();
        std::thread::spawn(move || jobs::pump(ev_rx, state, tray));
    }

    {
        let (state, queue) = (state.clone(), queue.clone());
        std::thread::spawn(move || watch::run(state, queue));
    }
    // After the bind: the thread sleeps 30 s before its first check.
    update::start(state.clone());
    // No service answered: this process is the service and shows the hive
    // for the files it was started with, or the settings window when it was
    // started as `kawarod settings` (S-086 AC1).
    if let Some(files) = open_files
        && let Err(e) = server::open(&state, files, None, None)
    {
        eprintln!("kawarod: {e}");
    }
    if open_settings {
        server::settings(&state);
    }
    // After an update the user started from the settings window, the new
    // daemon reopens it on the Updates page (S-099 B5).
    if let Some(dir) = Config::path().and_then(|p| p.parent().map(std::path::Path::to_path_buf)) {
        let config = lock(&state).config.clone();
        reopen::on_start(
            &dir,
            env!("CARGO_PKG_VERSION"),
            update_sys::unix_now(),
            &config,
        );
    }
    #[cfg(unix)]
    {
        let portal_shortcut = lock(&state).config.portal_shortcut;
        portal_bus::start(portal_shortcut, lang, state.clone());
    }

    let result = slint::run_event_loop_until_quit();
    queue.cancel_all();
    #[cfg(windows)]
    tray::stop();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("kawarod: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Sends one `open` line to the service on `endpoint` and waits for its
/// reply. `None` when no service answers, so the caller becomes the service.
fn send_open(endpoint: &transport::Endpoint, files: &[String]) -> Option<ExitCode> {
    let request = Request::Open {
        files: files.iter().map(PathBuf::from).collect(),
        token: None,
        at: None,
    };
    send_request(endpoint, &request)
}

/// Sends one `settings` request to the service on `endpoint` (S-086 AC1),
/// the same `Request::Settings` path `kawaro settings` uses, and waits for
/// its reply. `None` when no service answers, so the caller becomes the
/// service and opens the window itself.
fn send_settings(endpoint: &transport::Endpoint) -> Option<ExitCode> {
    send_request(endpoint, &Request::Settings { token: None })
}

/// Sends one request line to the service on `endpoint` and waits for its
/// reply. `None` when no service answers, so the caller becomes the service.
fn send_request(endpoint: &transport::Endpoint, request: &Request) -> Option<ExitCode> {
    use kawaro_core::ipc::Response;
    use std::io::{BufRead, BufReader, Write};
    let mut stream = transport::Stream::connect(endpoint).ok()?;
    #[cfg(windows)]
    shell_open::allow_foreground();
    let line = serde_json::to_string(request).ok()?;
    if writeln!(stream, "{line}").is_err() {
        eprintln!("kawarod: cannot send the request");
        return Some(ExitCode::FAILURE);
    }
    let mut reply = String::new();
    let read = BufReader::new(stream).read_line(&mut reply);
    match (read, serde_json::from_str::<Response>(&reply)) {
        (Ok(_), Ok(Response::Error { message })) => {
            eprintln!("kawarod: {message}");
            Some(ExitCode::FAILURE)
        }
        (Ok(_), Ok(_)) => Some(ExitCode::SUCCESS),
        _ => {
            eprintln!("kawarod: no reply from the running service");
            Some(ExitCode::FAILURE)
        }
    }
}

/// The service has no console on Windows: stderr goes to the log file.
#[cfg(windows)]
fn log_to_file() {
    let Some(path) = kawaro_core::paths::log_file() else {
        return;
    };
    if let Ok(file) = logfile::open_append(&path) {
        let _ = logfile::redirect_stderr(file);
    }
}
