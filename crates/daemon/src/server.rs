//! Socket server: one request per connection, see `kawaro_core::ipc`.

pub use crate::plan::plan;
use crate::state::{Shared, lock};
use crate::{notify, text, ui};
use kawaro_core::ipc::{Request, Response};
use kawaro_core::queue::Queue;
use kawaro_core::transport::{Listener, Stream, accept_backoff};
use kawaro_core::unsupported::{self, Outcome};
use kawaro_ui::HiveCell;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// The longest request line the daemon keeps (S-152 AC1), the same cap
/// the MCP server uses: a longer line gets one error reply and the
/// connection closes, so a client cannot grow the buffer without bound.
const MAX_REQUEST: usize = 1024 * 1024;

/// The text of the reply to a line over [`MAX_REQUEST`]. It rides the
/// ordinary `Response::Error` shape, so an older CLI prints it like any
/// daemon refusal.
const TOO_LONG: &str = "the request line is over 1 MiB";

/// How many request threads may run at once (S-152 AC2). Beyond this a
/// new connection gets the busy reply at once instead of a thread.
const MAX_HANDLERS: usize = 16;

/// The text of the reply when every handler slot is taken (S-152 AC2).
const BUSY: &str = "the daemon is busy: too many concurrent requests";

/// How long the daemon waits for the one request line before the
/// connection is dropped and the handler slot is freed (S-152 AC3). The
/// CLI writes its request right after the connect and itself waits ten
/// seconds for the reply, so the same ten seconds never breaks a real
/// client; it never touches the reply writes. Tests shorten it.
#[cfg(not(test))]
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
#[cfg(test)]
const REQUEST_TIMEOUT: Duration = Duration::from_millis(2000);

/// How long the rest of a refused line is read away after the refusal went
/// out (S-152 AC1). A socket closed while the client is still writing is
/// reset, and a reset drops what was written to it, so without this the
/// client of an oversized line can lose the refusal. The read ends as soon
/// as the client stops or closes.
const DRAIN_TIMEOUT: Duration = Duration::from_millis(500);

/// The identity of this daemon process (S-148 AC3).
///
/// It is computed once, at the first use, from the process id and the
/// system time, and it is never written to disk: it is not a secret and it
/// does not survive the process. A job reference that carries the instance
/// of an earlier daemon is refused, so a job number that a restart reused
/// is never taken for a job of the current daemon.
pub(crate) fn instance_id() -> &'static str {
    static INSTANCE: OnceLock<String> = OnceLock::new();
    INSTANCE.get_or_init(|| {
        let pid = std::process::id();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        format!("k-{pid:x}-{nanos:x}")
    })
}

/// The stable text of a job reference from an earlier daemon (S-148 AC3).
/// The wording never changes, so a script can match it.
const STALE_JOB: &str = "stale job reference: the daemon restarted, run `kawaro jobs` again";

/// The refusal of a job reference that does not belong to this daemon
/// (S-148 AC3). `None` means the reference belongs to this daemon, or the
/// client named no daemon at all and means the current one.
fn stale_instance(instance: Option<&str>) -> Option<String> {
    instance
        .filter(|want| *want != instance_id())
        .map(|_| String::from(STALE_JOB))
}

pub fn serve(listener: Listener, state: Shared, queue: Arc<Queue>) {
    // Failed accepts in a row; each one pauses, so an error does not spin.
    let mut errors: u32 = 0;
    // How many handler threads run right now (S-152 AC2).
    let handlers = Arc::new(std::sync::Mutex::new(0usize));
    loop {
        match listener.accept() {
            Ok(mut stream) => {
                errors = 0;
                // A client that never sends its line must not hold a
                // thread for good (S-152 AC3): the timeout covers the one
                // request read, never the reply writes.
                let _ = stream.set_read_timeout(Some(REQUEST_TIMEOUT));
                let mut running = lock(&handlers);
                if *running >= MAX_HANDLERS {
                    drop(running);
                    // The busy reply at once instead of a queued thread
                    // (S-152 AC2).
                    error(&mut stream, BUSY);
                    continue;
                }
                *running += 1;
                // The slot is released when the thread ends, normally or
                // by unwinding.
                let slot = Slot(Arc::clone(&handlers));
                let (state, queue) = (state.clone(), queue.clone());
                std::thread::spawn(move || {
                    handle(stream, &state, &queue);
                    drop(slot);
                });
            }
            Err(_) => {
                errors = errors.saturating_add(1);
                std::thread::sleep(accept_backoff(errors));
            }
        }
    }
}

/// One handler slot (S-152 AC2): taken before the thread spawns and
/// released when the thread ends.
struct Slot(Arc<std::sync::Mutex<usize>>);

impl Drop for Slot {
    fn drop(&mut self) {
        *lock(&self.0) -= 1;
    }
}

/// The log line for a refused `SetForegroundWindow` (S-046 AC4); nothing
/// when the call worked.
#[allow(dead_code)]
pub fn focus_log(ok: bool) -> Option<&'static str> {
    (!ok).then_some("kawarod: foreground refused")
}

/// Opens the Settings window for the current config (S-086 AC1): the one
/// path behind `Request::Settings`, `kawarod settings` and `kawaro settings`.
/// S-087 AC1 and D1: with no `welcome_seen` marker the same entry opens the
/// first-run welcome window instead.
pub fn settings(state: &Shared) {
    settings_with_token(state, None);
}

/// The same route with an activation token (S-131): the settings window asks
/// the compositor to activate it where the session allows it. The first-run
/// welcome ignores the token.
pub fn settings_with_token(state: &Shared, token: Option<String>) {
    let config = lock(state).config.clone();
    match kawaro_core::welcome::route(&config) {
        kawaro_core::welcome::Route::Welcome => ui::present_welcome(state),
        kawaro_core::welcome::Route::Settings => ui::open_settings_token(config, token),
    }
}

/// The S-021 rule on Windows (S-047 AC6, S-084 AC3): a drop request shows
/// the drop hive only during a real drag, that is with the trigger state of
/// a shipped mechanism (`trigger_down`): the drag button of the S-084
/// right-button drag (the manager decision D3), or the primary button of a
/// key hold. True when a request must be refused: a drop with no drag.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn drop_refused(is_drop: bool, trigger_down: bool) -> bool {
    is_drop && !kawaro_ui::drop_hive_allowed(kawaro_ui::Source::Shortcut, trigger_down)
}

/// Shows the hive for `files`. On Windows Explorer sends one file per
/// process, so the files of requests closer than the merge window share one
/// hive (S-046 AC8).
pub fn open(
    state: &Shared,
    files: Vec<PathBuf>,
    token: Option<String>,
    at: Option<(f64, f64)>,
) -> Result<(), String> {
    open_with(state, files, token, at, &mut |p| {
        ui::present(
            p.centre,
            p.message,
            p.suggestion,
            p.files,
            p.cells,
            p.token,
            p.at,
        );
    })
}

/// What the presenter is given for one shown hive (S-110 AC4 seam).
pub(crate) struct Presented {
    pub centre: String,
    pub message: String,
    pub suggestion: Option<String>,
    pub files: Vec<PathBuf>,
    pub cells: Vec<HiveCell>,
    pub token: Option<String>,
    pub at: Option<(f64, f64)>,
}

/// [`open`] with the presenter as a parameter, called once when a hive shows.
pub(crate) fn open_with(
    state: &Shared,
    files: Vec<PathBuf>,
    token: Option<String>,
    at: Option<(f64, f64)>,
    present: &mut dyn FnMut(Presented),
) -> Result<(), String> {
    #[cfg(windows)]
    let (files, _) = crate::shell_open::selection(state, files);
    let mut st = lock(state);
    let lang = st.lang;
    let outcome = st.classify(&files);
    if let Some(n) = unsupported::notification(&outcome, lang)
        .filter(|_| matches!(outcome, Outcome::NoSelection))
    {
        drop(st);
        notify::info(lang, &n);
        return Err(n);
    }
    // Only the files that can run are acted on; the rest are greyed cells.
    let p = plan(&outcome, &files, &st);
    st.pending = p.pending.clone();
    drop(st);
    let shown = p.pending.unwrap_or(files);
    present(Presented {
        centre: p.centre,
        message: p.message,
        suggestion: p.suggestion,
        files: shown,
        cells: p.cells,
        token,
        at,
    });
    Ok(())
}

/// The outcome of reading one request line (S-152 AC1).
enum Line {
    /// A complete line of at most [`MAX_REQUEST`] bytes, read as lossy
    /// UTF-8: bytes that are no text still end as one parse error reply
    /// instead of a silent close.
    Text(String),
    /// The line is longer than [`MAX_REQUEST`]; nothing past the cap was
    /// read. The caller writes the refusal and closes the connection.
    TooLong,
}

/// Reads the one request line from the stream itself, so the same stream
/// writes the reply. At most [`MAX_REQUEST`] bytes are kept (S-152 AC1):
/// a longer line answers [`Line::TooLong`] without reading the rest, so
/// the cap alone ends the read even when no newline ever comes.
fn read_request(stream: &mut impl Read) -> io::Result<Line> {
    let mut reader = BufReader::new(stream);
    let mut kept: Vec<u8> = Vec::new();
    loop {
        match reader.fill_buf() {
            Ok(available) => {
                if available.is_empty() {
                    break; // The client closed its end: the line is over.
                }
                let end = available.iter().position(|&byte| byte == b'\n');
                let take = end.unwrap_or(available.len());
                if kept.len() + take > MAX_REQUEST {
                    return Ok(Line::TooLong);
                }
                kept.extend_from_slice(&available[..take]);
                reader.consume(take + usize::from(end.is_some()));
                if end.is_some() {
                    break;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(Line::Text(String::from_utf8_lossy(&kept).into_owned()))
}

fn reply(stream: &mut Stream, r: &Response) {
    if let Ok(line) = serde_json::to_string(r) {
        let _ = writeln!(stream, "{line}");
    }
}

fn error(stream: &mut Stream, message: impl Into<String>) {
    reply(
        stream,
        &Response::Error {
            message: message.into(),
        },
    );
}

/// Reads the rest of a refused line away, so the refusal written before
/// reaches the client (see [`DRAIN_TIMEOUT`]). Stops when the client
/// stops or closes, or when the timeout passes.
fn drain(stream: &mut Stream) {
    if stream.set_read_timeout(Some(DRAIN_TIMEOUT)).is_err() {
        return;
    }
    let mut sink = [0u8; 64 * 1024];
    while let Ok(read) = stream.read(&mut sink) {
        if read == 0 {
            break;
        }
    }
}

/// One request per connection. `pub(crate)` for the S-086 routing tests,
/// which feed it from a fake listener.
pub(crate) fn handle(mut stream: Stream, state: &Shared, queue: &Arc<Queue>) {
    let line = match read_request(&mut stream) {
        Ok(Line::Text(line)) => line,
        // One typed refusal, then the connection closes (S-152 AC1). The
        // reply rides the ordinary `Response::Error` shape, so an older
        // CLI prints it like any daemon refusal.
        Ok(Line::TooLong) => {
            error(&mut stream, TOO_LONG);
            drain(&mut stream);
            return;
        }
        Err(_) => return,
    };
    let req: Request = match serde_json::from_str(&line) {
        Ok(r) => r,
        Err(e) => return error(&mut stream, format!("bad request: {e}")),
    };
    // A drop request on Windows shows a hive only during a real drag of a
    // shipped trigger (S-021, S-084 AC3): the primary button of a key hold
    // or the drag button of the right-button drag.
    #[cfg(windows)]
    if drop_refused(
        matches!(req, Request::Drop { .. }),
        crate::shell::primary_button_down() || crate::shell::drag_button_down(),
    ) {
        return reply(&mut stream, &Response::Ok);
    }
    // The held drop key (S-019e): the gate on the event loop decides when
    // the hive shows, so the client returns at once.
    if let Some(signal) = kawaro_core::hold::from_request(&req) {
        let token = if let Request::Drop { token, .. } = req {
            token
        } else {
            None
        };
        ui::hold_signal(signal, token, Instant::now(), state.clone());
        return reply(&mut stream, &Response::Ok);
    }
    match req {
        Request::Ping => reply(&mut stream, &Response::Ok),
        // S-120: the CLI asks before it sends explicit params, so an older
        // daemon cannot silently drop them. S-144-C adds the job results
        // capability to the same answer, and S-148 adds the instance of this
        // daemon, so a client can check a job reference later.
        Request::Version => reply(
            &mut stream,
            &Response::Version {
                version: env!("CARGO_PKG_VERSION").to_string(),
                run_params: true,
                job_results: true,
                instance: Some(instance_id().to_string()),
            },
        ),
        Request::Open { files, token, at } => match open(state, files, token, at) {
            Ok(()) => reply(&mut stream, &Response::Ok),
            Err(message) => error(&mut stream, message),
        },
        Request::Drop { token, at, .. } => {
            // The files come with the drag, when it enters the hive.
            let lang = {
                let mut st = lock(state);
                st.pending = None;
                st.lang
            };
            ui::present_drop(text::drop_waiting(lang), token, at);
            reply(&mut stream, &Response::Ok);
        }
        Request::Run {
            action,
            files,
            wait,
            params,
        } => {
            let mut st = lock(state);
            let Some(def) = st.registry.get(&action).cloned() else {
                return error(&mut stream, format!("unknown action `{action}`"));
            };
            // Explicit option values are resolved onto a copy of the registry
            // entry, so this run gets them and the next one does not (S-120).
            // An unknown key or a bad value is refused before any job starts.
            let def = match &params {
                Some(params) => match def.with_params(params) {
                    Ok(def) => def,
                    Err(e) => return error(&mut stream, e.to_string()),
                },
                None => def,
            };
            // Holding the lock while submitting keeps the pump from publishing
            // the first events before this client is subscribed.
            let job = crate::jobs::submit(&mut st, queue, def, files);
            if wait {
                if let Ok(s) = stream.try_clone() {
                    st.subscribers.entry(job).or_default().push(s);
                }
            } else {
                reply(&mut stream, &Response::Ok);
            }
        }
        Request::Actions { files } => {
            let actions = lock(state).summaries(&files);
            reply(&mut stream, &Response::Actions { actions });
        }
        // S-144-C: the results are session memory. The DTO is cloned while
        // the lock is held and the lock is released before the JSON line is
        // written, so a slow client never holds the daemon state.
        Request::Jobs => {
            let jobs = {
                let st = lock(state);
                crate::jobs::summaries(&st)
            };
            reply(
                &mut stream,
                &Response::Jobs {
                    jobs,
                    instance: Some(instance_id().to_string()),
                },
            );
        }
        Request::JobResults { job, instance } => {
            // S-148 AC3: a reference of an earlier daemon is refused before
            // anything is read, so a reused job number is never taken for a
            // job of this daemon.
            if let Some(message) = stale_instance(instance.as_deref()) {
                return error(&mut stream, message);
            }
            let detail = {
                let st = lock(state);
                crate::jobs::detail(&st, job)
            };
            reply(&mut stream, &Response::JobResults { job: detail });
        }
        Request::RetryJob { job, instance } => {
            if let Some(message) = stale_instance(instance.as_deref()) {
                return error(&mut stream, message);
            }
            // S-151: the claim is taken under the lock, then the lock is
            // released before the disk checks, so the event loop never waits
            // for them and a second retry of the same job is refused.
            let claim = {
                let mut st = lock(state);
                crate::jobs::begin_retry(&mut st, job)
            };
            if let Err(refusal) = claim {
                return error(&mut stream, refusal.reason());
            }
            match crate::jobs::retry(state, queue, job) {
                Ok(child) => reply(&mut stream, &Response::Retry { job: child }),
                Err(refusal) => error(&mut stream, refusal.reason()),
            }
        }
        Request::ClearJobResults => {
            crate::jobs::clear_completed(&mut lock(state));
            reply(&mut stream, &Response::Ok);
        }
        Request::CancelJob { job, instance } => {
            if let Some(message) = stale_instance(instance.as_deref()) {
                return error(&mut stream, message);
            }
            // S-148 AC4: only a job of this session that is still active can
            // be cancelled. A job that is missing or already finished gets
            // the explicit reason, and a repeated cancel of the same job is
            // harmless: it cancels nothing else and touches no file.
            let active = { lock(state).jobs.contains_key(&job) };
            if !active {
                return error(&mut stream, format!("no such active job: {job}"));
            }
            crate::jobs::cancel_job(queue, job);
            reply(&mut stream, &Response::Ok);
        }
        Request::CancelAll => {
            queue.cancel_all();
            reply(&mut stream, &Response::Ok);
        }
        Request::Settings { token } => {
            settings_with_token(state, token);
            reply(&mut stream, &Response::Ok);
        }
        Request::Reload => {
            lock(state).reload();
            reply(&mut stream, &Response::Ok);
        }
        // Taken by the gate above.
        Request::DropRelease | Request::DropOtherKey => reply(&mut stream, &Response::Ok),
        Request::HoldStatus => {
            let (last, ago_ms) = ui::last_hold().unzip();
            reply(
                &mut stream,
                &Response::Hold {
                    last: last.map(str::to_string),
                    ago_ms,
                },
            );
        }
        Request::UpdateCheck => {
            let (config, jobs, hive_open) = crate::update_sys::snapshot(state);
            let lang = lock(state).lang;
            // A download holds the update lock; answer `downloading` at once.
            let mut guard = crate::update_sys::shared().try_lock().ok();
            if let Some(update) = guard.as_mut() {
                update.running_jobs = jobs;
                update.hive_open = hive_open;
            }
            let (response, effects) = crate::update::check_or_busy(
                // `check_now(` or busy
                guard.as_deref_mut(),
                env!("CARGO_PKG_VERSION"),
                &config,
                &kawaro_core::update::fetch::CurlFetcher::system(),
                crate::update_sys::unix_now(),
            );
            drop(guard);
            reply(&mut stream, &response);
            crate::tray::refresh();
            crate::update_sys::run_effects(effects, lang);
        }
        Request::UpdateApply => {
            let (_, jobs, hive_open) = crate::update_sys::snapshot(state);
            let lang = lock(state).lang;
            let mut guard = crate::update_sys::shared().try_lock().ok();
            if let Some(update) = guard.as_mut() {
                update.running_jobs = jobs;
                update.hive_open = hive_open;
            }
            // `request_apply(` when the lock is free, the busy answer otherwise.
            let (response, effects) = crate::update::request_apply_or_busy(guard.as_deref_mut());
            drop(guard);
            reply(&mut stream, &response);
            crate::update_sys::run_effects(effects, lang);
        }
        Request::Quit => {
            reply(&mut stream, &Response::Ok);
            // An install asked for this quit: polls are still answered
            // `installing` for a moment before the window goes (S-101 B1).
            crate::update::hold_before_quit();
            ui::quit();
        }
    }
}

#[cfg(test)]
mod tests {
    // S-028b AC6 (backlog/S-028-review-fixes.md): `read_request` reads one
    // line from the stream itself, so the same stream writes the reply.
    use super::read_request;
    use std::io::{BufRead, BufReader, Cursor, Write};

    #[test]
    fn s028_ac6_read_request_reads_the_first_line_only() {
        let mut c = Cursor::new(b"{\"cmd\":\"ping\"}\n{\"x\":1}\n".to_vec());
        let super::Line::Text(line) = read_request(&mut c).unwrap() else {
            panic!("a short line is within the cap");
        };
        assert_eq!(line.trim_end(), "{\"cmd\":\"ping\"}");
        assert!(
            !line.contains("\"x\""),
            "the second line is not read: {line}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn s028_ac6_the_same_stream_writes_the_reply_after_read_request() {
        use kawaro_core::transport::{Bound, Endpoint, Listener, Stream};
        let dir = tempfile::tempdir().unwrap();
        let e = Endpoint::from_path(dir.path().join("kawaro.sock"));
        let listener = match Listener::bind(&e).unwrap() {
            Bound::Listening(l) => l,
            Bound::AlreadyRunning => panic!("nothing listens yet, bind must listen"),
        };
        let mut client = Stream::connect(&e).unwrap();
        let mut server = listener.accept().unwrap();
        client.write_all(b"{\"cmd\":\"ping\"}\n").unwrap();
        let super::Line::Text(line) = read_request(&mut server).unwrap() else {
            panic!("a short line is within the cap");
        };
        assert_eq!(line.trim_end(), "{\"cmd\":\"ping\"}");
        server.write_all(b"{\"status\":\"ok\"}\n").unwrap();
        let mut reply = String::new();
        BufReader::new(&mut client).read_line(&mut reply).unwrap();
        assert_eq!(reply, "{\"status\":\"ok\"}\n");
    }

    // S-120: explicit option values are resolved before a job is submitted,
    // and a refused value answers the caller with the option error text.
    #[cfg(unix)]
    #[test]
    fn s120_a_bad_run_param_is_refused_before_any_job() {
        use super::handle;
        use crate::state::{Shared, State};
        use kawaro_core::config::Config;
        use kawaro_core::queue::Queue;
        use kawaro_core::transport::{Bound, Endpoint, Listener, Stream};
        use std::sync::{Arc, Mutex, mpsc};

        let dir = tempfile::tempdir().unwrap();
        let endpoint = Endpoint::from_path(dir.path().join("kawaro.sock"));
        let Bound::Listening(listener) = Listener::bind(&endpoint).unwrap() else {
            panic!("nothing else listens in the temporary directory");
        };
        let mut client = Stream::connect(&endpoint).unwrap();
        let server = listener.accept().unwrap();
        writeln!(
            client,
            r#"{{"cmd":"run","action":"image.to-webp","files":["/tmp/x.png"],"wait":false,"params":{{"bogus":1}}}}"#
        )
        .unwrap();
        let state: Shared = Arc::new(Mutex::new(State::new(Config::default(), &[])));
        let (tx, _rx) = mpsc::channel();
        let queue = Arc::new(Queue::new(kawaro_engines::all(), 1, tx));
        handle(server, &state, &queue);
        let mut reply = String::new();
        BufReader::new(&mut client).read_line(&mut reply).unwrap();
        assert_eq!(
            reply.trim_end(),
            r#"{"status":"error","message":"unknown option `bogus`"}"#
        );
        assert!(
            state.lock().unwrap().jobs.is_empty(),
            "a refused run submits no job"
        );
    }
}

#[cfg(test)]
mod s152_tests;
