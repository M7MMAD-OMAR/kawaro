//! `kawaro`: thin client for the daemon, plus in-process conversion.

/// Like `println!`, but a closed stdout (for example `| head`) is not a panic.
macro_rules! out {
    ($($t:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), $($t)*);
    }};
}

mod capabilities;
mod client;
mod clipboard;
mod integration;
mod results;
mod spawn;
mod update;
mod update_sys;

use clap::{Parser, Subcommand};
use kawaro_core::engine::{Task, TaskDetail, detail_line};
use kawaro_core::hold::{Outcome, doctor_line_for};
use kawaro_core::i18n::Lang;
use kawaro_core::ipc::{Event, Request, Response};
use kawaro_core::queue::{self, JobEvent};
use kawaro_core::update::apply::{APPLY_MSI_FLAG, INSTALL_PRIVILEGED_FLAG, PkgKind};
use kawaro_core::{ActionDef, CancelToken, Engine, Registry};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::mpsc;

#[derive(Parser)]
#[command(
    name = "kawaro",
    version,
    about = "Local file conversion from your file manager"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Show the hive for these files (starts the daemon when needed).
    Open {
        /// xdg-activation token or startup id from the caller.
        #[arg(long)]
        token: Option<String>,
        /// Read the files from the clipboard (text/uri-list).
        #[arg(long)]
        from_clipboard: bool,
        /// The pointer position "X,Y" in global logical coordinates, for
        /// example from `hyprctl cursorpos`.
        #[arg(long, value_parser = parse_at, allow_hyphen_values = true)]
        at: Option<(f64, f64)>,
        files: Vec<PathBuf>,
    },
    /// Show the hive waiting for files dragged onto it, for a keyboard
    /// shortcut pressed while dragging (starts the daemon when needed).
    Drop {
        /// xdg-activation token or startup id from the caller.
        #[arg(long)]
        token: Option<String>,
        /// The pointer position "X,Y" in global logical coordinates, for
        /// example from `hyprctl cursorpos`.
        #[arg(long, value_parser = parse_at, allow_hyphen_values = true)]
        at: Option<(f64, f64)>,
        /// The press of a held key: the daemon shows the hive once the key
        /// has been held for `hold_ms` (config.toml, 400 ms by default).
        #[arg(long, conflicts_with = "release")]
        hold: bool,
        /// The release of that key: closes a hive shown by `--hold`, or
        /// cancels it before it shows. Never starts the daemon.
        #[arg(long)]
        release: bool,
        /// Another key went down while the drop key is held (S-102): ends a
        /// press that has not shown yet. Never starts the daemon.
        #[arg(long = "other-key", conflicts_with_all = ["release", "hold"])]
        other_key: bool,
    },
    /// Check for an update, download and verify it, and install it
    /// (`kawaro update --help` lists the options).
    #[command(disable_help_flag = true)]
    Update {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Convert in this process, without the daemon.
    Convert {
        /// Target extension, for example webp.
        #[arg(long)]
        to: String,
        /// Quality 1..100 for lossy formats.
        #[arg(long)]
        quality: Option<i64>,
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// Run one action by id. Uses the daemon when it runs, otherwise runs here.
    Run {
        action: String,
        /// Wait for the daemon to finish and print the results.
        #[arg(long)]
        wait: bool,
        /// Set one option value for this run only, repeatable. KEY is a field
        /// id or a param key; VALUE is a TOML scalar, so true and false, an
        /// integer, a float, or a quoted string:
        /// --set 'quality=60' --set 'preset="ebook"'.
        #[arg(long = "set", value_name = "KEY=VALUE")]
        set: Vec<String>,
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// List the actions offered for these files, or print the options schema
    /// of one action.
    Actions {
        /// Print JSON instead of a table.
        #[arg(long)]
        json: bool,
        /// Print the options schema of the action named by --id, as JSON.
        #[arg(long, requires = "id", conflicts_with_all = ["json", "files"])]
        schema: bool,
        /// The action whose options schema to print (with --schema).
        #[arg(long)]
        id: Option<String>,
        #[arg(required_unless_present = "schema")]
        files: Vec<PathBuf>,
    },
    /// Open the settings window (starts the daemon when needed). This is
    /// what the app launcher entry runs.
    Settings,
    /// Report which engines and helper tools this system has.
    Doctor {
        /// Hyprland: write or update the Kawaro bind file and remove stale
        /// launchers in `~/.local/bin`.
        #[arg(long)]
        repair: bool,
    },
    /// Add or remove the Explorer right click menu (Windows).
    Integration {
        #[command(subcommand)]
        action: IntegrationCmd,
    },
    /// Serve the Model Context Protocol on stdin and stdout for a local AI
    /// app (off unless [mcp] enabled = true in config.toml), or print the
    /// snippet that host needs.
    Mcp {
        /// Path to config.toml (default: the user's config file).
        #[arg(long)]
        config: Option<PathBuf>,
        /// Print the host snippet instead of serving.
        #[arg(long, value_name = "HOST")]
        snippet: Option<String>,
    },
    /// Start the daemon in the foreground.
    Daemon,
    /// Check that the daemon answers.
    Ping,
    /// Make the daemon re-read settings and action files.
    Reload,
    /// Stop the daemon.
    Quit,
    /// List the jobs of this session with their outcome counts (S-144-C).
    /// Reads the running daemon; it never starts one.
    Jobs {
        /// Print JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// Show what happened to one job, unit by unit (S-144-C). Reads the
    /// running daemon; it never starts one.
    Results {
        /// The job to show: a job number, or INSTANCE:JOB for a reference
        /// that is checked against the daemon that answers. Required unless
        /// --clear is given.
        #[arg(
            value_name = "JOB",
            required_unless_present = "clear",
            value_parser = parse_job_ref
        )]
        job: Option<JobRef>,
        /// Forget the completed jobs of this session; active jobs keep
        /// running. Takes no job id.
        #[arg(long, conflicts_with_all = ["job", "json"])]
        clear: bool,
        /// Print JSON instead of a table.
        #[arg(long, conflicts_with = "clear")]
        json: bool,
    },
    /// Retry the failed units of a finished job as a new job (S-144-C).
    /// The daemon checks the stored action, its options and the current
    /// inputs first, so a changed job is refused rather than rewritten.
    Retry {
        /// The job to retry: a job number, or INSTANCE:JOB for a reference
        /// that is checked against the daemon that answers.
        #[arg(value_name = "JOB", value_parser = parse_job_ref)]
        job: JobRef,
    },
    /// Ask the queue to cancel one job (S-144-C).
    Cancel {
        /// The job to cancel: a job number, or INSTANCE:JOB for a reference
        /// that is checked against the daemon that answers.
        #[arg(value_name = "JOB", value_parser = parse_job_ref)]
        job: JobRef,
    },
}

#[derive(Subcommand)]
enum IntegrationCmd {
    /// Add the right click menu item for the folder this program is in.
    Install {
        /// Print the reg.exe commands instead of running them.
        #[arg(long)]
        dry_run: bool,
        /// Program folder to register (default: the executable's folder).
        #[arg(long, hide = true)]
        dir: Option<PathBuf>,
    },
    /// Remove the right click menu item.
    Uninstall {
        /// Print the reg.exe commands instead of running them.
        #[arg(long)]
        dry_run: bool,
    },
}

/// The privileged install step that `pkexec` runs (root only), S-054a.
#[derive(Parser)]
#[command(name = "update", bin_name = "kawaro update")]
struct Privileged {
    /// Install this verified package as root.
    #[arg(long, value_name = "FILE")]
    install_privileged: PathBuf,
    /// The signed SHA-256 of the package, lowercase hex.
    #[arg(long)]
    sha256: String,
    /// The package format.
    #[arg(long, value_parser = parse_kind)]
    kind: PkgKind,
}

/// A job reference on the command line (S-148 AC3).
///
/// A plain job number names a job of the daemon that answers now. A
/// reference with an instance names a job of one daemon lifecycle, so a
/// reference taken before a restart is refused by the daemon instead of
/// hitting a job number that the restart reused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobRef {
    /// The daemon instance the reference was taken from, when the user gave
    /// one.
    pub instance: Option<String>,
    /// The job number inside that daemon.
    pub job: u64,
}

/// Parses `JOB` or `INSTANCE:JOB` (S-148 AC3).
fn parse_job_ref(text: &str) -> Result<JobRef, String> {
    match text.rsplit_once(':') {
        Some((instance, job)) => {
            let job = job.parse::<u64>().map_err(|_| bad_job_ref(text))?;
            if !is_instance(instance) {
                return Err(bad_job_ref(text));
            }
            Ok(JobRef {
                instance: Some(instance.to_string()),
                job,
            })
        }
        None => {
            let job = text.parse::<u64>().map_err(|_| bad_job_ref(text))?;
            Ok(JobRef {
                instance: None,
                job,
            })
        }
    }
}

/// The reason a job reference is refused.
fn bad_job_ref(text: &str) -> String {
    format!("expected a job number, or INSTANCE:JOB like k-1a2b-3c4d:7, got {text:?}")
}

/// True when the text looks like a daemon instance: letters, digits, the
/// dash and the underscore. A path or a sentence is refused here, before it
/// reaches the daemon.
fn is_instance(text: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    !text.is_empty() && text.chars().all(plain)
}

fn parse_kind(text: &str) -> Result<PkgKind, String> {
    PkgKind::parse(text).ok_or_else(|| "expected rpm or deb".to_string())
}

/// The entry of the detached Windows update helper
/// (`update --apply-msi <msi>`), S-054a AC7.
#[derive(Parser)]
#[command(name = "update", bin_name = "kawaro update")]
struct ApplyMsi {
    /// The downloaded MSI the helper installs with msiexec.
    #[arg(long, value_name = "MSI")]
    apply_msi: PathBuf,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Cmd::Integration { action } = cli.cmd {
        return match action {
            IntegrationCmd::Install { dry_run, dir } => integration::install(dry_run, dir),
            IntegrationCmd::Uninstall { dry_run } => integration::uninstall(dry_run),
        };
    }
    if let Cmd::Update { args } = cli.cmd {
        // `--install-privileged FILE` or `--install-privileged=FILE`.
        let privileged = |a: &String| {
            a.strip_prefix(INSTALL_PRIVILEGED_FLAG)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('='))
        };
        if args.iter().any(privileged) {
            let words = std::iter::once("update".to_string()).chain(args);
            let p = Privileged::parse_from(words);
            return update(p.install_privileged, p.sha256, p.kind);
        }
        // `--apply-msi FILE` or `--apply-msi=FILE`: the entry of the
        // detached Windows update helper copy.
        let msi_flag = |a: &String| {
            a.strip_prefix(APPLY_MSI_FLAG)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('='))
        };
        if args.iter().any(msi_flag) {
            let words = std::iter::once("update".to_string()).chain(args);
            let p = ApplyMsi::parse_from(words);
            return apply_msi(p.apply_msi);
        }
        return update_sys::run(&args);
    }
    let result = match cli.cmd {
        Cmd::Open {
            token,
            from_clipboard,
            at,
            files,
        } => open(token, from_clipboard, at, files),
        Cmd::Drop { release: true, .. } => drop_release(),
        Cmd::Drop {
            other_key: true, ..
        } => drop_other_key(),
        Cmd::Drop {
            token, at, hold, ..
        } => drop_hive(token, at, hold),
        Cmd::Convert { to, quality, files } => convert(&to, quality, &files),
        Cmd::Run {
            action,
            wait,
            set,
            files,
        } => run(&action, wait, &set, &files),
        Cmd::Actions {
            json,
            schema,
            id,
            files,
        } => actions(json, schema, id.as_deref(), &files),
        Cmd::Settings => {
            let token = resolve_token(None, &|k| std::env::var(k).ok());
            client::ensure_daemon()
                .and_then(|()| client::request(&Request::Settings { token }))
                .map(|_| ())
        }
        Cmd::Doctor { repair: true } => repair(),
        Cmd::Doctor { repair: false } => {
            doctor();
            Ok(())
        }
        Cmd::Mcp { config, snippet } => mcp(config, snippet),
        Cmd::Daemon => client::exec_daemon(),
        Cmd::Ping => client::request(&Request::Ping).map(|_| out!("pong")),
        Cmd::Reload => client::request(&Request::Reload).map(|_| ()),
        Cmd::Quit => client::request(&Request::Quit).map(|_| ()),
        Cmd::Jobs { json } => results::list(json),
        Cmd::Results { job, clear, json } => match (clear, job) {
            (true, _) => results::clear(),
            (false, Some(job)) => results::show(job, json),
            (false, None) => Err(String::from("results needs a job id, or --clear")),
        },
        Cmd::Retry { job } => results::retry(job),
        Cmd::Cancel { job } => results::cancel(job),
        Cmd::Integration { .. } | Cmd::Update { .. } => unreachable!("handled above"),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // An empty message means the line was already printed.
            if !e.is_empty() {
                eprintln!("kawaro: {e}");
            }
            ExitCode::FAILURE
        }
    }
}

/// `update --apply-msi <msi>`: the entry of the detached helper copy. It
/// waits for the daemon to exit, runs `msiexec` on the MSI, writes the
/// result and starts a daemon again (`helper_main`), and the exit code
/// reports the outcome. The MSI apply exists on Windows only (S-054a AC7).
fn apply_msi(msi: PathBuf) -> ExitCode {
    #[cfg(windows)]
    {
        use kawaro_core::update::apply::helper_main;
        use kawaro_core::update::result::Outcome;
        let result = helper_main(&msi);
        if result.outcome == Outcome::Installed {
            println!("kawaro: update: installed {}", result.version);
            ExitCode::SUCCESS
        } else {
            eprintln!("kawaro: update: install failed: {:?}", result.outcome);
            ExitCode::FAILURE
        }
    }
    #[cfg(not(windows))]
    {
        let _ = msi;
        eprintln!("kawaro: update: the MSI apply exists on Windows only");
        ExitCode::FAILURE
    }
}

/// `update --install-privileged`: refuses unless root (exit 77, before the
/// file is looked at), then installs the copy of the package.
fn update(file: PathBuf, sha256: String, kind: PkgKind) -> ExitCode {
    #[cfg(unix)]
    {
        use kawaro_core::update::apply::{Programs, effective_uid, install_privileged, root_gate};
        // An unreadable status counts as not root.
        let uid = std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| effective_uid(&s))
            .unwrap_or(u32::MAX);
        if let Err(code) = root_gate(uid) {
            eprintln!("kawaro: update --install-privileged must run as root");
            return ExitCode::from(code as u8);
        }
        match install_privileged(
            &file,
            &sha256,
            kind,
            Path::new("/var/tmp"),
            &Programs::system(),
        ) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("kawaro: update: {e}");
                ExitCode::FAILURE
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (file, sha256, kind);
        eprintln!("kawaro: update: the privileged install exists on Linux only");
        ExitCode::FAILURE
    }
}

type Res<T> = Result<T, String>;

fn absolute(files: Vec<PathBuf>) -> Res<Vec<PathBuf>> {
    files
        .into_iter()
        .map(|f| std::path::absolute(&f).map_err(|e| format!("{}: {e}", f.display())))
        .collect()
}

fn existing(files: &[PathBuf]) -> Res<()> {
    match files.iter().find(|f| !f.is_file()) {
        Some(f) => Err(format!("not a file: {}", f.display())),
        None => Ok(()),
    }
}

fn open(
    token: Option<String>,
    from_clipboard: bool,
    at: Option<(f64, f64)>,
    mut files: Vec<PathBuf>,
) -> Res<()> {
    if from_clipboard {
        files.extend(clipboard::read_files()?);
    }
    let files = absolute(files)?;
    if files.is_empty() {
        return Err("no files".into());
    }
    let token = resolve_token(token, &|k| std::env::var(k).ok());
    client::ensure_daemon()?;
    client::request(&Request::Open { files, token, at }).map(|_| ())
}

fn drop_hive(token: Option<String>, at: Option<(f64, f64)>, hold: bool) -> Res<()> {
    let token = resolve_token(token, &|k| std::env::var(k).ok());
    if let Err(e) = client::ensure_daemon() {
        if hold {
            // S-102 AC2: a press that reached no daemon is logged.
            eprintln!("{}", Outcome::DaemonDown.log_line());
        }
        return Err(e);
    }
    client::request(&Request::Drop { token, at, hold }).map(|_| ())
}

/// Another key went down with the drop key held. With no daemon there is no
/// press to end, so that is not an error.
fn drop_other_key() -> Res<()> {
    if client::daemon_up() {
        client::request(&Request::DropOtherKey)?;
    }
    Ok(())
}

/// A key release whose press reached no daemon has nothing to close, so a
/// daemon that does not answer is not an error here.
fn drop_release() -> Res<()> {
    if client::daemon_up() {
        client::request(&Request::DropRelease)?;
    }
    Ok(())
}

/// `X,Y` with optional spaces after the comma, as `hyprctl cursorpos`
/// prints it.
fn parse_at(s: &str) -> Result<(f64, f64), String> {
    let bad = || format!("expected X,Y (two numbers), got {s:?}");
    let (x, y) = s.split_once(',').ok_or_else(bad)?;
    let num = |v: &str| v.trim().parse::<f64>().ok().filter(|n| n.is_finite());
    match (num(x), num(y)) {
        (Some(x), Some(y)) => Ok((x, y)),
        _ => Err(bad()),
    }
}

/// `--token` first, then the variables launchers set: Wayland's
/// XDG_ACTIVATION_TOKEN, then X11's DESKTOP_STARTUP_ID. Empty values are skipped.
fn resolve_token(arg: Option<String>, env: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    arg.into_iter()
        .chain(env("XDG_ACTIVATION_TOKEN"))
        .chain(env("DESKTOP_STARTUP_ID"))
        .find(|t| !t.is_empty())
}

fn engines() -> Vec<Arc<dyn Engine>> {
    kawaro_engines::all()
}

fn engine_for(id: &str) -> Res<Arc<dyn Engine>> {
    engines()
        .into_iter()
        .find(|e| e.id() == id && e.available())
        .ok_or_else(|| format!("engine `{id}` is not available"))
}

/// The registry with the user's action files, plus a note per file that
/// could not be loaded or that replaced a registered id (S-157).
fn registry_with_notes() -> (Registry, Vec<kawaro_core::action::RegistryNote>) {
    let mut reg = Registry::builtin();
    let notes = kawaro_core::config::Config::actions_dir()
        .map(|dir| reg.add_dir_lenient(&dir))
        .unwrap_or_default();
    (reg, notes)
}

fn registry() -> Registry {
    let (reg, notes) = registry_with_notes();
    // S-157: one line per file that could not be loaded.
    for note in &notes {
        eprintln!("kawaro: user actions: {}: {}", note.file, note.reason);
    }
    reg
}

fn available_ids() -> Vec<String> {
    // S-164: the listing answers from the program lookup only, so the
    // FFmpeg probe children never run here. A real job probes through
    // `Engine::run` and `engine_for`.
    engines()
        .iter()
        .filter(|e| e.cheap_available())
        .map(|e| e.id().to_string())
        .collect()
}

fn matching(reg: &Registry, files: &[PathBuf]) -> Vec<ActionDef> {
    let ids = available_ids();
    let paths: Vec<&Path> = files.iter().map(PathBuf::as_path).collect();
    reg.matching(&paths, &|e| ids.iter().any(|i| i == e))
        .into_iter()
        .cloned()
        .collect()
}

/// Runs one action here, printing outputs and errors. Fails when any file failed.
fn run_local(action: &ActionDef, files: &[PathBuf]) -> Res<()> {
    let engine = engine_for(&action.engine)?;
    let (tx, rx) = mpsc::channel();
    let outputs = queue::run_job(0, action, files, engine.as_ref(), &CancelToken::new(), &tx);
    drop(tx);
    let mut failed = 0;
    let mut details: std::collections::HashMap<PathBuf, TaskDetail> =
        std::collections::HashMap::new();
    for ev in rx {
        match ev {
            JobEvent::TaskFailed { input, error, .. } => {
                eprintln!("failed: {}: {error}", input.display());
                failed += 1;
            }
            JobEvent::TaskDone {
                output,
                detail: Some(detail),
                ..
            } => {
                details.insert(output, detail);
            }
            JobEvent::TaskSkipped { input, .. } => out!("{}", skip_line(&input)),
            _ => {}
        }
    }
    for o in &outputs {
        out!("{}", o.display());
        // S-132: the result line with the final and source sizes.
        if let Some(detail) = details.get(o) {
            out!("{}", detail_line(detail, Lang::En));
        }
    }
    if failed > 0 {
        Err(format!("{failed} file(s) failed"))
    } else {
        Ok(())
    }
}

fn convert(to: &str, quality: Option<i64>, files: &[PathBuf]) -> Res<()> {
    let files = absolute(files.to_vec())?;
    existing(&files)?;
    let to = to.trim_start_matches('.').to_ascii_lowercase();
    let reg = registry();
    let candidates = matching(&reg, &files);
    // A plain format conversion: same extension, no suffix, per file.
    let mut action = candidates
        .iter()
        .find(|a| a.output.ext == to && a.output.suffix.is_empty())
        .cloned()
        .ok_or_else(|| {
            let exts: Vec<&str> = candidates
                .iter()
                .filter(|a| a.output.suffix.is_empty() && !a.output.ext.is_empty())
                .map(|a| a.output.ext.as_str())
                .collect();
            format!(
                "cannot convert these files to `{to}`; available: {}",
                exts.join(", ")
            )
        })?;
    if let Some(q) = quality {
        // One validator (S-160): the action's options decide whether a
        // quality field exists and what bounds it carries.
        let mut explicit = toml::Table::new();
        explicit.insert(String::from("quality"), q.into());
        action = action.with_params(&explicit).map_err(|e| e.to_string())?;
    }
    run_local(&action, &files)
}

fn run(id: &str, wait: bool, set: &[String], files: &[PathBuf]) -> Res<()> {
    let files = absolute(files.to_vec())?;
    existing(&files)?;
    let reg = registry();
    let action = reg
        .get(id)
        .ok_or_else(|| format!("unknown action `{id}`"))?
        .clone();
    let params = set_params(set)?;
    if !client::daemon_up() {
        return run_local(&resolved(&action, &params)?, &files);
    }
    // An older daemon would ignore `params` without a word, so a client with
    // values asks first and runs here when the answer is no (S-120).
    if !params.is_empty() && !daemon_takes_params() {
        eprintln!(
            "kawaro: the running daemon is older than this kawaro and cannot take run parameters, running in this process"
        );
        return run_local(&resolved(&action, &params)?, &files);
    }
    let req = Request::Run {
        action: id.to_string(),
        // The closure below reads the same list to name the source size.
        files: files.clone(),
        wait,
        params: (!params.is_empty()).then_some(params),
    };
    if !wait {
        return client::request(&req).map(|_| ());
    }
    let mut failed = 0;
    client::stream(&req, |resp| {
        if let Response::Event { event } = resp {
            match event {
                Event::TaskDone { output, .. } => {
                    out!("{}", output.display());
                    // S-132: the daemon does not stream the detail, so the
                    // engine reads it back from the finished output.
                    if let Some(detail) = engine_detail(&action, &files, &output) {
                        out!("{}", detail_line(&detail, Lang::En));
                    }
                }
                Event::TaskSkipped { input, .. } => out!("{}", skip_line(&input)),
                Event::TaskFailed { input, error, .. } => {
                    eprintln!("failed: {}: {error}", input.display());
                    failed += 1;
                }
                Event::Finished { .. } => return false,
                _ => {}
            }
        }
        true
    })?;
    if failed > 0 {
        Err(format!("{failed} file(s) failed"))
    } else {
        Ok(())
    }
}

/// The line a skipped task prints (S-133): English like the rest of the
/// CLI, and a skip is not a failure, so the exit code stays 0.
fn skip_line(input: &Path) -> String {
    format!(
        "skipped: {}: already optimized: the compressed result is not smaller, the original is kept",
        input.display()
    )
}

/// The structured result of one finished output (S-132), read from the
/// output header by the engine; the source size comes from the input the
/// output was named after, or the first input for a combined action.
fn engine_detail(action: &ActionDef, files: &[PathBuf], output: &Path) -> Option<TaskDetail> {
    let input = files
        .iter()
        .find(|input| {
            match (
                input.file_stem().and_then(|s| s.to_str()),
                output.file_stem().and_then(|s| s.to_str()),
            ) {
                (Some(input_stem), Some(output_stem)) => output_stem
                    .strip_suffix(&action.output.suffix)
                    .is_some_and(|base| base == input_stem),
                _ => false,
            }
        })
        .or_else(|| files.first())?;
    let task = Task {
        action_id: action.id.clone(),
        op: action.op.clone(),
        params: action.params.clone(),
        inputs: vec![input.clone()],
        output: output.to_path_buf(),
    };
    engine_for(&action.engine).ok()?.result_detail(&task)
}

/// The explicit `--set` values as a table; the last value of a key wins.
fn set_params(set: &[String]) -> Res<toml::Table> {
    let mut table = toml::Table::new();
    for arg in set {
        let (key, value) = parse_set(arg)?;
        table.insert(key, value);
    }
    Ok(table)
}

/// `KEY=VALUE` as an option key and a TOML scalar.
fn parse_set(arg: &str) -> Res<(String, toml::Value)> {
    let (key, value) = arg
        .split_once('=')
        .ok_or_else(|| format!("--set needs KEY=VALUE, got `{arg}`"))?;
    let key = key.trim();
    if key.is_empty() {
        return Err(format!("--set needs a key before the =, got `{arg}`"));
    }
    let value = parse_scalar(value.trim()).map_err(|e| format!("option `{key}`: {e}"))?;
    Ok((key.to_string(), value))
}

/// One TOML scalar: true or false, an integer, a float, or a quoted string.
fn parse_scalar(text: &str) -> Result<toml::Value, String> {
    match text {
        "true" => return Ok(toml::Value::Boolean(true)),
        "false" => return Ok(toml::Value::Boolean(false)),
        _ => {}
    }
    if let Ok(n) = text.parse::<i64>() {
        return Ok(toml::Value::Integer(n));
    }
    if let Ok(f) = text.parse::<f64>()
        && f.is_finite()
    {
        return Ok(toml::Value::Float(f));
    }
    // A quoted string is a TOML value, but a TOML document is a table. One
    // wrapped key gives the TOML string rules (basic, literal and escapes) and
    // rejects arrays, tables and dates.
    let mut wrapped = String::from("v = ");
    wrapped.push_str(text);
    let table: toml::Table = toml::from_str(&wrapped).map_err(|_| scalar_error())?;
    match (table.len(), table.get("v")) {
        (1, Some(toml::Value::String(s))) => Ok(toml::Value::String(s.clone())),
        _ => Err(scalar_error()),
    }
}

fn scalar_error() -> String {
    String::from("expected a TOML scalar: true, false, an integer, a float, or a quoted string")
}

/// True when the running daemon takes `Request::Run` params (S-120).
fn daemon_takes_params() -> bool {
    matches!(
        client::request(&Request::Version),
        Ok(Response::Version {
            run_params: true,
            ..
        })
    )
}

/// The action with the explicit values applied, for a run in this process.
fn resolved(action: &ActionDef, params: &toml::Table) -> Res<ActionDef> {
    action.with_params(params).map_err(|e| e.to_string())
}

fn on_path(tool: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(tool).is_file()))
        .unwrap_or(false)
}

fn doctor() {
    reload_running_daemon();
    let mark = |ok: bool| if ok { "ok     " } else { "missing" };
    let all_engines = engines();
    out!("engines");
    for e in &all_engines {
        out!("  {} {}", mark(e.available()), e.id());
    }
    out!("tools");
    use kawaro_engines::locate::Program;
    // Every engine tool resolves through the engines' shared lookup so
    // doctor and the engines never disagree (S-080).
    let engine_tools: [(&str, &str, Program); 7] = [
        ("ffmpeg", "video and audio", Program::Ffmpeg),
        ("ffprobe", "video and audio progress", Program::Ffprobe),
        ("soffice", "documents", Program::Office),
        (
            "gs",
            "PDF compression and pages to images",
            Program::Ghostscript,
        ),
        ("pdftotext", "PDF to text", Program::Pdftotext),
        ("qpdf", "PDF linearize, cleanup and check", Program::Qpdf),
        (
            "tesseract",
            "printed text from a picture",
            Program::Tesseract,
        ),
    ];
    for (tool, why, program) in engine_tools {
        let path = kawaro_engines::locate::find(program).map(|p| p.to_string_lossy().into_owned());
        out!(
            "  {} {tool:<10} {why} {}",
            mark(path.is_some()),
            path.as_deref().unwrap_or("")
        );
    }
    // The plain PATH tools probe PATH directly.
    let plain_tools: [(&str, &str); 4] = [
        ("wl-paste", "open from clipboard on Wayland"),
        ("xclip", "open from clipboard on X11"),
        ("xdg-open", "open folder from notifications"),
        ("kawarod", "background service"),
    ];
    for (tool, why) in plain_tools {
        let path = on_path(tool).then(|| tool.to_string());
        out!(
            "  {} {tool:<10} {why} {}",
            mark(path.is_some()),
            path.as_deref().unwrap_or("")
        );
    }
    out!("service");
    let up = client::daemon_up();
    out!(
        "  {} kawarod answering on {}",
        mark(up),
        kawaro_core::transport::endpoint()
    );
    let last = match client::request(&Request::HoldStatus) {
        Ok(Response::Hold { last, ago_ms }) => {
            kawaro_core::hold::last_from_status(last.as_deref(), ago_ms)
        }
        _ => None,
    };
    let binds = read_binds();
    let bind = drop_bind(binds.as_deref());
    out!("{}", doctor_line_for(&bind, up, last));
    if let Some(line) = drop_key_state_line(binds.as_deref(), bind) {
        out!("{line}");
    }
    // S-157: the same lines the daemon and the MCP server print to stderr,
    // here on stdout with the file paths.
    let (reg, notes) = registry_with_notes();
    out!("user actions");
    if notes.is_empty() {
        out!("  ok");
    } else {
        for note in &notes {
            out!("  {}: {}", note.file, note.reason);
        }
    }
    // S-158: the settings keys that were read but not used, one line per key.
    out!("settings");
    let warnings = settings_warnings();
    if warnings.is_empty() {
        out!("  ok");
    } else {
        for w in warnings {
            out!("  {w}");
        }
    }
    let ocr = kawaro_engines::ocr::OcrEngine::discover();
    let reports = capabilities::evaluate(&reg, &all_engines, &ocr);
    let lang = Lang::detect();
    for line in capabilities::format_unavailable(&reports, lang) {
        out!("{line}");
    }
}

/// The settings warnings of the user's config.toml (S-158): the unknown top
/// level keys from kawaro-core and the unusable `[mcp]` keys from the MCP
/// config, one line each, with the file path.
fn settings_warnings() -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(path) = kawaro_core::config::Config::path() {
        let (_, warnings) = kawaro_core::config::Config::load_from_with_warnings(&path);
        lines.extend(warnings);
    }
    if let Some(path) = kawaro_mcp::Config::default_path() {
        let (_, warnings) = kawaro_mcp::Config::from_file_with_warnings(&path);
        lines.extend(warnings);
    }
    lines
}

/// Asks the running daemon to reload its settings, its actions and its engine
/// availability (S-145), so a tool installed after the daemon started is
/// seen. A daemon that does not run is left alone: this never starts one.
/// The line says what happened, and nothing is printed when no daemon
/// answered.
fn reload_running_daemon() {
    if matches!(client::request(&Request::Reload), Ok(Response::Ok)) {
        out!("daemon: reloaded");
    }
}

/// The `drop key state:` line (S-111), or none when nothing is known.
fn drop_key_state_line(binds: Option<&str>, bind: kawaro_core::hold::BindState) -> Option<String> {
    use kawaro_core::hyprland_bind::{
        StateInput, drop_key_state, fallback_key, foreign_on, message, state_in,
    };
    let denied = kawaro_core::config::Config::path()
        .map(|p| !kawaro_core::config::Config::load_from(&p).0.portal_shortcut)
        .unwrap_or(false);
    let input = StateInput {
        key: "Alt".into(),
        bind,
        foreign: binds.is_some_and(|b| foreign_on(b, "Alt")),
        denied,
        fallback: binds.and_then(fallback_key),
    };
    let lang = Lang::detect();
    drop_key_state(&input)
        .map(|s| format!("{} {}", message(lang, "state.prefix"), state_in(lang, &s)))
}

/// `kawaro doctor --repair` (S-111): Hyprland only. Writes the Kawaro owned
/// bind file, removes stale launchers, reloads once when something changed.
fn repair() -> Res<()> {
    use kawaro_core::hyprland_bind::{
        MergeError, Syntax, foreign_on, hyprland_bind_text, merge_block, message, stale_launchers,
    };
    reload_running_daemon();
    let lang = Lang::detect();
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
        out!("{}", message(lang, "repair.not_hyprland"));
        return Ok(());
    }
    if read_binds().is_some_and(|b| foreign_on(&b, "Alt")) {
        out!(
            "{}",
            message(lang, "repair.conflict").replace("{key}", "Alt")
        );
        return Err(String::new());
    }
    let dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .ok_or("no config folder")?
        .join("hypr");
    let (syntax, name) = if dir.join("hyprland.lua").is_file() {
        (Syntax::Lua, "kawaro.lua")
    } else {
        (Syntax::Hyprlang, "kawaro.conf")
    };
    let file = dir.join(name);
    let bin = if on_path("kawaro") {
        "kawaro"
    } else {
        "/usr/bin/kawaro"
    };
    let block = hyprland_bind_text("Alt", syntax, bin);
    let existing = std::fs::read_to_string(&file).ok();
    let old = existing.clone().unwrap_or_default();
    let merged = merge_block(&old, &block).map_err(|e| match e {
        MergeError::Unbalanced => format!("{}: kawaro markers do not match", file.display()),
        MergeError::Duplicate => format!("{}: more than one kawaro block", file.display()),
    })?;
    if existing.is_some() && merged == old {
        out!("{}", message(lang, "repair.nothing"));
    } else {
        let had_block = old.contains("kawaro:begin");
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let tmp = dir.join(format!(".{name}.tmp"));
        std::fs::write(&tmp, &merged)
            .and_then(|()| std::fs::rename(&tmp, &file))
            .map_err(|e| format!("{}: {e}", file.display()))?;
        let key = if had_block {
            "repair.updated"
        } else {
            "repair.wrote"
        };
        out!("{}", message(lang, key));
        let reloaded = hyprctl().arg("reload").status().is_ok_and(|s| s.success());
        if !reloaded {
            eprintln!("kawaro: hyprctl reload failed");
        }
    }
    // Stale launchers in ~/.local/bin that a packaged install replaces.
    let local = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/bin"));
    if let Some(local) = local.filter(|d| d.is_dir()) {
        let names: Vec<String> = std::fs::read_dir(&local)
            .map(|r| {
                r.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        let listing: Vec<&str> = names.iter().map(String::as_str).collect();
        let installed: Vec<&str> = ["kawaro", "kawarod"]
            .into_iter()
            .filter(|n| installed_outside(n, &local))
            .collect();
        let plan = stale_launchers(&listing, &installed);
        for n in &plan.remove {
            let path = local.join(n);
            std::fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            out!(
                "{}",
                message(lang, "launcher.removed").replace("{path}", &path.display().to_string())
            );
        }
        if !plan.keep.is_empty() {
            out!("{}", message(lang, "launcher.keep"));
        }
    }
    Ok(())
}

/// A binary named `name` on PATH in a folder other than `skip`. `/usr/bin`
/// counts because it is on PATH.
fn installed_outside(name: &str, skip: &std::path::Path) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d != skip && d.join(name).is_file()))
}

/// A `hyprctl` command whose PATH also holds the system folders, so a
/// `hyprctl` that is a shell script finds its tools in a trimmed session.
fn hyprctl() -> std::process::Command {
    let mut paths: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    paths.extend(["/usr/bin", "/bin"].map(PathBuf::from));
    let mut c = std::process::Command::new("hyprctl");
    if let Ok(joined) = std::env::join_paths(paths) {
        c.env("PATH", joined);
    }
    c
}

/// `hyprctl binds -j` output, or `None` when it is absent or failed.
fn read_binds() -> Option<String> {
    hyprctl()
        .args(["binds", "-j"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// The drop key bind of this Hyprland session
/// (`kawaro_core::hold::bind_state` says what each outcome means).
fn drop_bind(binds: Option<&str>) -> kawaro_core::hold::BindState {
    use kawaro_core::hold::{Hyprctl, bind_state};
    bind_state(binds.map_or(Hyprctl::Failed, Hyprctl::Json))
}

fn actions(json: bool, schema: bool, id: Option<&str>, files: &[PathBuf]) -> Res<()> {
    let reg = registry();
    if schema {
        let id = id.ok_or("--schema needs an action id (--id)")?;
        if json {
            return Err(String::from("--schema cannot be combined with --json"));
        }
        if !files.is_empty() {
            return Err(String::from("--schema takes no files"));
        }
        let action = reg
            .get(id)
            .ok_or_else(|| format!("unknown action `{id}`"))?;
        let document = match &action.options {
            Some(options) => options.params_schema(),
            None => serde_json::json!({
                "type": "object",
                "properties": {},
                "additionalProperties": false,
            }),
        };
        out!(
            "{}",
            serde_json::to_string_pretty(&document).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    let files = absolute(files.to_vec())?;
    let lang = Lang::detect();
    let list = matching(&reg, &files);
    if json {
        let v: Vec<_> = list
            .iter()
            .map(|a| {
                serde_json::json!({
                    "id": a.id, "ring": a.ring,
                    "code": a.code.get(lang), "label": a.label.get(lang),
                })
            })
            .collect();
        out!(
            "{}",
            serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?
        );
    } else {
        for a in list {
            out!(
                "{}\t{}\t{}\t{}",
                a.id,
                a.ring,
                a.code.get(lang),
                a.label.get(lang)
            );
        }
    }
    Ok(())
}

/// `kawaro mcp`: the stdio server, or the snippet a host configuration
/// needs. The snippet is printed even when the server is disabled, so a user
/// who has to add file access to a host can copy it first.
fn mcp(config: Option<PathBuf>, snippet: Option<String>) -> Res<()> {
    match snippet {
        Some(host) => host_snippet(&host),
        None => kawaro_mcp::run_stdio(config).map_err(|e| e.to_string()),
    }
}

/// One JSON object for the four supported hosts. Claude, Cursor and LM Studio
/// all read the same `mcpServers` object.
fn host_snippet(host: &str) -> Res<()> {
    if !["claude", "cursor", "lm-studio", "generic"].contains(&host) {
        return Err(format!(
            "unknown host `{host}`; expected claude, cursor, lm-studio or generic"
        ));
    }
    // Spelled exactly as the hosts' configuration files expect it.
    const SNIPPET: &str = r#"{"mcpServers":{"kawaro":{"command":"kawaro","args":["mcp"]}}}"#;
    out!("{}", SNIPPET);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Cli, Cmd, JobRef, resolve_token};

    /// The job reference of a parsed job command.
    fn job_ref(cmd: Cmd) -> JobRef {
        match cmd {
            Cmd::Cancel { job } => job,
            Cmd::Retry { job } => job,
            Cmd::Results { job, .. } => job.expect("the results command names a job"),
            _ => panic!("not a job command"),
        }
    }

    // S-144-C: the results commands parse, and the clap rules keep `--clear`
    // away from a job id and `--json` away from `--clear`. Source only: this
    // case is never executed in this pass.
    #[test]
    fn s144c_results_commands_parse_and_keep_their_conflicts() {
        use clap::Parser;
        let cli = Cli::try_parse_from(["kawaro", "jobs"]).unwrap();
        assert!(matches!(cli.cmd, Cmd::Jobs { json: false }));
        let cli = Cli::try_parse_from(["kawaro", "jobs", "--json"]).unwrap();
        assert!(matches!(cli.cmd, Cmd::Jobs { json: true }));

        let cli = Cli::try_parse_from(["kawaro", "results", "7"]).unwrap();
        let job = job_ref(cli.cmd);
        assert_eq!(job.job, 7);
        assert!(job.instance.is_none(), "no instance is sent");
        let cli = Cli::try_parse_from(["kawaro", "results", "7", "--json"]).unwrap();
        assert_eq!(job_ref(cli.cmd).job, 7);
        let cli = Cli::try_parse_from(["kawaro", "results", "--clear"]).unwrap();
        assert!(matches!(
            cli.cmd,
            Cmd::Results {
                job: None,
                clear: true,
                json: false,
            }
        ));
        // A job id and --clear never go together, and --json alone names no job.
        assert!(Cli::try_parse_from(["kawaro", "results", "7", "--clear"]).is_err());
        assert!(Cli::try_parse_from(["kawaro", "results", "--json"]).is_err());
        assert!(Cli::try_parse_from(["kawaro", "results", "--clear", "--json"]).is_err());

        let cli = Cli::try_parse_from(["kawaro", "retry", "3"]).unwrap();
        assert_eq!(job_ref(cli.cmd).job, 3);
        let cli = Cli::try_parse_from(["kawaro", "cancel", "3"]).unwrap();
        assert_eq!(job_ref(cli.cmd).job, 3);
    }

    // S-148 AC3: a job reference is a job number, or a job number with the
    // daemon instance it was taken from.
    #[test]
    fn s148_a_job_reference_is_a_job_or_an_instance_and_a_job() {
        use super::parse_job_ref;
        use clap::Parser;
        let plain = parse_job_ref("7").unwrap();
        assert_eq!(plain.job, 7);
        assert!(plain.instance.is_none());
        let checked = parse_job_ref("k-1a2b-3c4d:7").unwrap();
        assert_eq!(checked.job, 7);
        assert_eq!(checked.instance.as_deref(), Some("k-1a2b-3c4d"));
        // A text that is no job number and no reference is refused, and the
        // reason names the two accepted forms.
        let err = parse_job_ref("seven").unwrap_err();
        assert!(err.contains("JOB"), "{err}");
        assert!(parse_job_ref("k-1a2b:seven").is_err());
        assert!(parse_job_ref("k-1a2b:").is_err());
        assert!(parse_job_ref("a b:7").is_err());
        assert!(parse_job_ref("-1").is_err());

        let cli = Cli::try_parse_from(["kawaro", "cancel", "k-1a2b-3c4d:7"]).unwrap();
        let job = job_ref(cli.cmd);
        assert_eq!(job.job, 7);
        assert_eq!(job.instance.as_deref(), Some("k-1a2b-3c4d"));
        let cli = Cli::try_parse_from(["kawaro", "results", "k-1a2b-3c4d:7"]).unwrap();
        assert_eq!(job_ref(cli.cmd).job, 7);
        // A reference that is not one is refused by the parser, before the
        // command runs.
        assert!(Cli::try_parse_from(["kawaro", "cancel", "seven"]).is_err());
    }

    #[test]
    fn token_comes_from_the_flag_then_wayland_then_x11() {
        let env = |vars: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                vars.iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| v.to_string())
            }
        };
        let both = env(&[
            ("XDG_ACTIVATION_TOKEN", "wl"),
            ("DESKTOP_STARTUP_ID", "x11"),
        ]);
        assert_eq!(
            resolve_token(Some("flag".into()), &both).as_deref(),
            Some("flag")
        );
        assert_eq!(resolve_token(None, &both).as_deref(), Some("wl"));
        let x11 = env(&[("DESKTOP_STARTUP_ID", "x11")]);
        assert_eq!(resolve_token(None, &x11).as_deref(), Some("x11"));
        let blank = env(&[("XDG_ACTIVATION_TOKEN", ""), ("DESKTOP_STARTUP_ID", "x11")]);
        assert_eq!(
            resolve_token(Some(String::new()), &blank).as_deref(),
            Some("x11")
        );
        assert_eq!(resolve_token(None, &env(&[])), None);
    }

    use super::{parse_scalar, parse_set, set_params};

    #[test]
    fn s120_set_parses_a_toml_scalar_and_names_the_key() {
        assert_eq!(
            parse_set("quality=60").unwrap(),
            (String::from("quality"), toml::Value::Integer(60))
        );
        assert_eq!(
            parse_set("flag=true").unwrap().1,
            toml::Value::Boolean(true)
        );
        assert_eq!(
            parse_set("flag=false").unwrap().1,
            toml::Value::Boolean(false)
        );
        assert_eq!(parse_set("ratio=0.5").unwrap().1, toml::Value::Float(0.5));
        assert_eq!(
            parse_set("preset=\"ebook\"").unwrap().1,
            toml::Value::String(String::from("ebook"))
        );
        assert_eq!(
            parse_set(" preset = \"ebook\" ").unwrap().0,
            String::from("preset")
        );
        // A bare word is not a TOML scalar, and the key is named.
        let err = parse_set("preset=ebook").unwrap_err();
        assert!(err.contains("preset"), "{err}");
        assert!(parse_set("quality").unwrap_err().contains("KEY=VALUE"));
        assert!(parse_set("=1").unwrap_err().contains("key"));
        assert_eq!(
            parse_scalar("x").unwrap_err(),
            String::from(
                "expected a TOML scalar: true, false, an integer, a float, or a quoted string"
            )
        );
    }

    #[test]
    fn s120_duplicate_set_keys_keep_the_last_value() {
        let params = set_params(&[String::from("quality=60"), String::from("quality=70")]).unwrap();
        assert_eq!(
            params.get("quality").and_then(toml::Value::as_integer),
            Some(70)
        );
        assert!(set_params(&[]).unwrap().is_empty());
    }
}
