//! Status gathering and the `applied.json` record.

use std::path::PathBuf;

use serde_json::{json, Map, Value};

use crate::fsutil::{self, Result};
use crate::paths::{self, TemplateEntry};
use crate::tpl;

#[derive(Debug, Clone)]
pub struct TemplateState {
    pub mode: String,
    pub version: String,
    pub file: PathBuf,
    pub status: &'static str,
    pub patched: bool,
    pub has_backup: bool,
}

#[derive(Debug, Clone)]
pub struct State {
    pub version: &'static str,
    pub wb_home: PathBuf,
    pub wb_home_exists: bool,
    pub state_home: PathBuf,
    pub inject_file: PathBuf,
    pub inject_exists: bool,
    pub inject_bytes: u64,
    pub plugin_dir: PathBuf,
    pub plugin_installed: bool,
    pub templates: Vec<TemplateState>,
    pub patched_count: usize,
    pub template_count: usize,
    pub backup_count: usize,
    pub fragments: usize,
    pub exe: Option<PathBuf>,
}

/// Inspect the profile without modifying anything.
pub fn gather_state() -> Result<State> {
    let p = paths::state_paths();
    let wb_home = paths::wb_home();

    let mut templates = Vec::new();
    for t in paths::enumerate_prompt_templates() {
        let (status, patched) = match fsutil::read_to_string_opt(&t.file)? {
            Some(raw) => {
                let p = tpl::is_patched(&raw);
                (if p { "patched" } else { "clean" }, p)
            }
            None => ("missing", false),
        };
        templates.push(TemplateState {
            mode: t.mode.clone(),
            version: t.version.clone(),
            file: t.file.clone(),
            status,
            patched,
            has_backup: paths::backup_path_for(&t.file).is_file(),
        });
    }

    let inject_exists = p.inject.is_file();
    let inject_bytes = if inject_exists {
        std::fs::metadata(&p.inject).map(|m| m.len()).unwrap_or(0)
    } else {
        0
    };

    let plugin_dir = paths::local_plugin_dir();
    let plugin_installed = plugin_dir
        .join(".workbuddy-plugin")
        .join("plugin.json")
        .is_file();

    Ok(State {
        version: paths::VERSION,
        wb_home_exists: wb_home.is_dir(),
        wb_home,
        state_home: p.home.clone(),
        inject_file: p.inject.clone(),
        inject_exists,
        inject_bytes,
        plugin_dir,
        plugin_installed,
        patched_count: templates.iter().filter(|t| t.patched).count(),
        template_count: templates.len(),
        backup_count: templates.iter().filter(|t| t.has_backup).count(),
        templates,
        fragments: paths::count_fragment_files(),
        exe: std::env::current_exe().ok(),
    })
}

impl State {
    pub fn to_json(&self) -> Value {
        json!({
            "version": self.version,
            "wbHome": self.wb_home,
            "wbHomeExists": self.wb_home_exists,
            "stateHome": self.state_home,
            "injectFile": self.inject_file,
            "injectExists": self.inject_exists,
            "injectBytes": self.inject_bytes,
            "pluginDir": self.plugin_dir,
            "pluginInstalled": self.plugin_installed,
            "exe": self.exe,
            "templateCount": self.template_count,
            "patchedCount": self.patched_count,
            "backupCount": self.backup_count,
            "fragments": self.fragments,
            "templates": self.templates.iter().map(|t| json!({
                "mode": t.mode,
                "version": t.version,
                "file": t.file,
                "status": t.status,
                "patched": t.patched,
                "backup": t.has_backup,
            })).collect::<Vec<_>>(),
        })
    }
}

/// Record which templates were touched, for `status` and auditing.
pub fn write_applied(files: &[PathBuf]) -> Result<()> {
    let p = paths::ensure_state_dirs()?;
    if files.is_empty() {
        return fsutil::remove_file_if_exists(&p.applied);
    }
    let data = json!({
        "version": paths::VERSION,
        "at": crate::timefmt::now_iso8601(),
        "files": files.iter().map(|f| Value::String(f.to_string_lossy().into_owned())).collect::<Vec<_>>(),
    });
    let mut s = serde_json::to_string_pretty(&data).unwrap_or_else(|_| "{}".into());
    s.push('\n');
    fsutil::write_atomic(&p.applied, &s)
}

/// Read `applied.json`, or `None` when it is absent or unparseable.
pub fn read_applied() -> Option<Value> {
    let p = paths::state_paths();
    let raw = fsutil::read_to_string_opt(&p.applied).ok()??;
    serde_json::from_str(&raw).ok()
}

/// Templates whose status counts as "ours is in place".
pub fn applied_files(templates: &[TemplateEntry], statuses: &[tpl::ApplyStatus]) -> Vec<PathBuf> {
    templates
        .iter()
        .zip(statuses.iter())
        .filter(|(_, s)| matches!(s, tpl::ApplyStatus::Applied | tpl::ApplyStatus::Already))
        .map(|(t, _)| t.file.clone())
        .collect()
}

/// Entries of a JSON log file, most recent last. Unparseable lines are skipped.
pub fn read_log_entries(path: &std::path::Path, limit: usize) -> (Vec<Value>, usize) {
    let Ok(Some(raw)) = fsutil::read_to_string_opt(path) else {
        return (Vec::new(), 0);
    };
    let all: Vec<&str> = raw.lines().filter(|l| !l.trim().is_empty()).collect();
    let total = all.len();
    let tail: Vec<Value> = all
        .iter()
        .rev()
        .take(limit)
        .rev()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .collect();
    (tail, total)
}

/// Convenience: empty JSON object.
pub fn empty_obj() -> Value {
    Value::Object(Map::new())
}
