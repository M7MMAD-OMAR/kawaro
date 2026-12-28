//! The engine contract. An engine turns one [`Task`] into exactly one output
//! file at `task.output`, a temporary path the queue later renames
//! atomically. Engines never choose output names and never touch inputs.

use crate::media::MediaKind;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// One unit of work handed to an engine.
#[derive(Clone, Debug)]
pub struct Task {
    /// Action id from the registry, for logs and errors.
    pub action_id: String,
    /// Engine-specific operation name, from the action TOML `op` field.
    pub op: String,
    /// Engine-specific parameters, from the action TOML `[action.params]` table.
    pub params: toml::Table,
    /// One input for per-file actions, all inputs in selection order for combined ones.
    pub inputs: Vec<PathBuf>,
    /// Temporary path to write. Same directory as the final output, so the
    /// final rename is atomic. Its extension is the final extension.
    pub output: PathBuf,
}

impl Task {
    pub fn param_str(&self, key: &str) -> Option<&str> {
        self.params.get(key).and_then(|v| v.as_str())
    }
    pub fn param_i64(&self, key: &str) -> Option<i64> {
        self.params.get(key).and_then(|v| v.as_integer())
    }
    pub fn param_f64(&self, key: &str) -> Option<f64> {
        self.params
            .get(key)
            .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64)))
    }
    pub fn param_bool(&self, key: &str) -> Option<bool> {
        self.params.get(key).and_then(|v| v.as_bool())
    }
}

/// Progress callback, fraction in `0.0..=1.0`. Cheap to call often.
pub type Progress<'a> = &'a (dyn Fn(f32) + Send + Sync);

/// Cooperative cancellation shared between the queue and an engine.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
    /// Convenience for engines: `token.check()?` between steps.
    pub fn check(&self) -> Result<(), EngineError> {
        if self.is_cancelled() {
            Err(EngineError::Cancelled)
        } else {
            Ok(())
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("cancelled")]
    Cancelled,
    #[error("unsupported operation `{0}`")]
    UnsupportedOp(String),
    #[error("bad parameter `{name}`: {reason}")]
    BadParam { name: String, reason: String },
    #[error("cannot read {path}: {reason}")]
    Input { path: PathBuf, reason: String },
    #[error("engine tool not available: {0}")]
    Unavailable(String),
    #[error("{0}")]
    Failed(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Rough cost of a task, for ordering and for the progress indicator.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Estimate {
    pub seconds: f32,
    pub memory_mb: u32,
}

/// The structured result of one task (S-132): the final and the source size
/// and the byte count, so every surface localizes its own line instead of
/// parsing a preformatted string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskDetail {
    pub width: u32,
    pub height: u32,
    pub source_width: u32,
    pub source_height: u32,
    pub bytes: u64,
    pub downscaled: bool,
}

/// The one detail line a surface prints (S-132 AC3), in `lang`:
/// "1536 x 1024, 4242 bytes (downscaled from 2400 x 1600)", or without the
/// source phrase when nothing was downscaled.
pub fn detail_line(detail: &TaskDetail, lang: crate::i18n::Lang) -> String {
    let sizes = format!(
        "{} x {}, {} bytes",
        detail.width, detail.height, detail.bytes
    );
    if !detail.downscaled {
        return sizes;
    }
    match lang {
        crate::i18n::Lang::Ar => format!(
            "{sizes} (مصغّرة من {} x {})",
            detail.source_width, detail.source_height
        ),
        crate::i18n::Lang::En => format!(
            "{sizes} (downscaled from {} x {})",
            detail.source_width, detail.source_height
        ),
    }
}

/// What one task did (S-133): wrote its output, or deliberately wrote none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskOutcome {
    /// The task wrote `task.output`.
    Written,
    /// The task deliberately wrote nothing, for the closed reason.
    Skipped(SkipReason),
}

/// Why a task deliberately wrote nothing (S-133), serialized kebab-case so
/// every surface formats it in its own language.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SkipReason {
    /// The result would not be smaller, so the original is kept.
    AlreadyOptimized,
}

pub trait Engine: Send + Sync {
    /// Matches the `engine` field of action TOML files.
    fn id(&self) -> &'static str;

    /// False when an external tool is missing. Actions of unavailable engines
    /// are hidden from the hive.
    fn available(&self) -> bool {
        true
    }

    /// Availability from the program lookup alone, without running any
    /// child process (S-161). The daemon start and the CLI listing answer
    /// their callers with this, so a probe can never delay them: a found
    /// program counts as available until the real probe says otherwise,
    /// and the probe result follows on the daemon's background probe
    /// thread.
    ///
    /// The default is [`Engine::available`], which for every built in
    /// engine is a lookup. Only an engine whose availability needs a real
    /// probe overrides this.
    fn cheap_available(&self) -> bool {
        self.available()
    }

    /// Re-runs the program lookup of this engine, so a tool that was
    /// installed after the daemon started is seen without a restart (S-145).
    ///
    /// The default does nothing: an engine that needs no external program
    /// (the image engine and the built-in PDF engine) has nothing to look
    /// up. An engine that runs an external program replaces its stored
    /// program with a fresh lookup of the same kind it used at start.
    ///
    /// A refresh never starts a child process, never installs anything,
    /// never uses the network and never touches a file of the user. It only
    /// reads the file system to find the program.
    fn refresh(&self) {}

    /// Operations this engine understands, as (op, accepted input kinds).
    fn capabilities(&self) -> Vec<(&'static str, Vec<MediaKind>)>;

    fn estimate(&self, task: &Task) -> Estimate {
        let bytes: u64 = task
            .inputs
            .iter()
            .filter_map(|p| std::fs::metadata(p).ok())
            .map(|m| m.len())
            .sum();
        Estimate {
            seconds: bytes as f32 / 50_000_000.0,
            memory_mb: (bytes / 1_000_000) as u32 * 4 + 16,
        }
    }

    /// Writes `task.output`. Must call `progress` at least once with 1.0 on
    /// success and must return [`EngineError::Cancelled`] soon after `cancel`
    /// fires. A partial `task.output` left behind is removed by the queue.
    /// Runs the task (S-133): `Written` after writing `task.output`, or
    /// `Skipped` when the task deliberately writes nothing. Every existing
    /// engine returns `Written`; `EngineError` stays for real failures,
    /// cancellations and bad parameters. The queue removes a temp file left
    /// by a skip.
    fn run(
        &self,
        task: &Task,
        progress: Progress,
        cancel: &CancelToken,
    ) -> Result<TaskOutcome, EngineError>;

    /// The structured result of the task that just ran (S-132), when the
    /// engine has one; surfaces fall back to the path and bytes line.
    fn result_detail(&self, _task: &Task) -> Option<TaskDetail> {
        None
    }
}
