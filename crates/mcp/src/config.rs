//! The `[mcp]` section of config.toml (S-121).
//!
//! The server is off by default: a host configuration alone must not be able
//! to start it. Every key falls back to its default when it is missing or
//! has the wrong type, so a broken section never stops the CLI from
//! printing the disabled error the user needs to see.

use std::path::{Path, PathBuf};

/// Settings of the MCP server, read from the `[mcp]` table.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// Serve at all. Off by default.
    pub enabled: bool,
    /// Refuse every tool that writes a file. On by default.
    pub read_only: bool,
    /// Folders a tool may read from or write into, before `~` expansion and
    /// canonicalisation. Empty means no path passes.
    pub allowed_roots: Vec<PathBuf>,
    /// Most files one call may take.
    pub max_files: usize,
    /// Append one JSON line per `tools/call`.
    pub audit: bool,
    /// Longest side of the PNG preview of a result, in pixels.
    pub preview_px: u32,
    /// Where the audit lines go (S-134): read from `[mcp] audit_path` as a
    /// string and kept as written (an absolute, `~` or relative path), then
    /// resolved by [`Config::resolved_audit_path`]. `None` means the default
    /// in the Kawaro config folder. Setting it directly is the test seam.
    pub audit_path: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            read_only: true,
            allowed_roots: Vec::new(),
            max_files: 50,
            audit: true,
            preview_px: 512,
            audit_path: None,
        }
    }
}

/// The keys of the `[mcp]` table (S-121). Anything else in the table warns
/// as unknown and is still ignored (S-158).
const KNOWN_KEYS: &[&str] = &[
    "enabled",
    "read_only",
    "allowed_roots",
    "max_files",
    "audit",
    "preview_px",
    "audit_path",
];

/// What a TOML value is, for a warning line (S-158).
fn found(v: &toml::Value) -> String {
    match v {
        toml::Value::String(s) => format!("the string {s:?}"),
        toml::Value::Integer(n) => format!("the integer {n}"),
        toml::Value::Float(f) => format!("the float {f}"),
        toml::Value::Boolean(b) => format!("the boolean {b}"),
        toml::Value::Datetime(_) => String::from("a datetime"),
        toml::Value::Array(_) => String::from("an array"),
        toml::Value::Table(_) => String::from("a table"),
    }
}

/// One warning line for `key`, which should have been `expected` (S-158).
fn wrong_type(key: &str, expected: &str, v: &toml::Value) -> String {
    format!("[mcp] {key}: expected {expected}, found {}", found(v))
}

impl Config {
    /// Reads the `[mcp]` table and collects one warning per key that is
    /// present but not usable (S-158): a key of the wrong type, a value
    /// outside its range, or an unknown key. Every parsed value stays what
    /// it was before the warnings existed.
    pub fn from_table_with_warnings(t: &toml::Table) -> (Self, Vec<String>) {
        let mut config = Self::default();
        let mut warnings = Vec::new();
        let Some(mcp) = t.get("mcp") else {
            return (config, warnings);
        };
        let Some(mcp) = mcp.as_table() else {
            warnings.push(format!("[mcp]: expected a table, found {}", found(mcp)));
            return (config, warnings);
        };
        for key in mcp.keys() {
            if !KNOWN_KEYS.contains(&key.as_str()) {
                warnings.push(format!("[mcp] {key}: unknown key, ignored"));
            }
        }
        for (key, field) in [
            ("enabled", &mut config.enabled),
            ("read_only", &mut config.read_only),
            ("audit", &mut config.audit),
        ] {
            if let Some(v) = mcp.get(key) {
                match v.as_bool() {
                    Some(b) => *field = b,
                    None => warnings.push(wrong_type(key, "a boolean", v)),
                }
            }
        }
        if let Some(v) = mcp.get("allowed_roots") {
            match v.as_array() {
                Some(list) => {
                    config.allowed_roots = list
                        .iter()
                        .filter_map(toml::Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(PathBuf::from)
                        .collect();
                    if list.iter().any(|v| v.as_str().is_none()) {
                        warnings.push(wrong_type("allowed_roots", "an array of strings", v));
                    }
                }
                None => warnings.push(wrong_type("allowed_roots", "an array of strings", v)),
            }
        }
        if let Some(v) = mcp.get("max_files") {
            match v.as_integer() {
                Some(n) if n > 0 => config.max_files = usize::try_from(n).unwrap_or(usize::MAX),
                _ => warnings.push(wrong_type("max_files", "a positive integer", v)),
            }
        }
        if let Some(v) = mcp.get("preview_px") {
            match v.as_integer() {
                Some(n) if n > 0 => config.preview_px = u32::try_from(n).unwrap_or(u32::MAX),
                _ => warnings.push(wrong_type("preview_px", "a positive integer", v)),
            }
        }
        if let Some(v) = mcp.get("audit_path") {
            match v.as_str() {
                Some(s) if !s.is_empty() => config.audit_path = Some(PathBuf::from(s)),
                _ => warnings.push(wrong_type("audit_path", "a non-empty string", v)),
            }
        }
        (config, warnings)
    }

    /// Reads the `[mcp]` table. The keys are the snake case names of the
    /// contract (S-121): no aliases, so the file and the ADR agree. Unknown
    /// keys and missing keys keep the defaults, a key of the wrong type is
    /// ignored, and each of those warns (S-158).
    pub fn from_table(t: &toml::Table) -> Self {
        Self::from_table_with_warnings(t).0
    }

    /// Reads a config.toml file, with one line per warning (S-158). A
    /// missing file is the defaults without a warning; an unreadable or
    /// broken one is the defaults plus one warning.
    pub fn from_file_with_warnings(path: &Path) -> (Self, Vec<String>) {
        match std::fs::read_to_string(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Self::default(), Vec::new()),
            Err(e) => (Self::default(), vec![format!("{}: {e}", path.display())]),
            Ok(text) => match toml::from_str::<toml::Table>(&text) {
                Ok(table) => {
                    let (config, warnings) = Self::from_table_with_warnings(&table);
                    (
                        config,
                        warnings
                            .into_iter()
                            .map(|w| format!("{}: {w}", path.display()))
                            .collect(),
                    )
                }
                Err(e) => (Self::default(), vec![format!("{}: {e}", path.display())]),
            },
        }
    }

    /// Reads a config.toml file. A missing file is the defaults without a
    /// warning; an unreadable, broken or mistyped one is the values plus
    /// the warnings joined in the one warning string (S-158).
    pub fn from_file(path: &Path) -> (Self, Option<String>) {
        let (config, warnings) = Self::from_file_with_warnings(path);
        let joined = warnings.join("\n");
        (config, (!joined.is_empty()).then_some(joined))
    }

    /// The user's config.toml.
    pub fn default_path() -> Option<PathBuf> {
        kawaro_core::config::Config::path()
    }

    /// The file the audit writer uses (S-134): the configured `audit_path`
    /// with its `~` and relative rules, or `mcp-audit.jsonl` in the Kawaro
    /// config folder when the key is absent.
    pub fn resolved_audit_path(&self) -> Option<PathBuf> {
        let config_dir = kawaro_core::paths::config_dir();
        match &self.audit_path {
            Some(path) => Some(resolve_audit_path(path, config_dir.as_deref())),
            None => config_dir.map(|dir| dir.join(DEFAULT_AUDIT_FILE)),
        }
    }

    /// The allowed roots that exist on this machine: `~` expanded with HOME,
    /// made absolute, canonicalised, folders only. Order is kept.
    pub fn resolved_roots(&self) -> Vec<PathBuf> {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        self.allowed_roots
            .iter()
            .filter_map(|root| resolve_root(root, home.as_deref()))
            .collect()
    }
}

/// The default audit file name inside the Kawaro config folder.
const DEFAULT_AUDIT_FILE: &str = "mcp-audit.jsonl";

/// A configured audit path: `~` and `~/...` expand with HOME and stay
/// literal when HOME is unset, an absolute path is used as written, and a
/// relative path is joined to the Kawaro config folder.
fn resolve_audit_path(path: &Path, config_dir: Option<&Path>) -> PathBuf {
    let text = path.to_string_lossy();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if text == "~" {
        return home.unwrap_or_else(|| path.to_path_buf());
    }
    if let Some(rest) = text.strip_prefix("~/") {
        return home.map_or_else(|| path.to_path_buf(), |home| home.join(rest));
    }
    if path.is_absolute() {
        return path.to_path_buf();
    }
    config_dir.map_or_else(|| path.to_path_buf(), |dir| dir.join(path))
}

/// One root: `~` and `~/` expand with HOME, then absolute, canonical and a
/// folder check. A root that does not resolve to a folder is dropped.
fn resolve_root(root: &Path, home: Option<&Path>) -> Option<PathBuf> {
    let text = root.to_string_lossy();
    let expanded = if text == "~" {
        home?.to_path_buf()
    } else if let Some(rest) = text.strip_prefix("~/") {
        home?.join(rest)
    } else {
        root.to_path_buf()
    };
    let absolute = std::path::absolute(&expanded).ok()?;
    let canonical = std::fs::canonicalize(&absolute).ok()?;
    canonical.is_dir().then_some(canonical)
}
