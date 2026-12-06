//! Locating the WorkBuddy profile, the state home, and the templates inside it.

use std::env;
use std::path::{Path, PathBuf};

use crate::fsutil::{self, Result};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Prompt-template plugin directories we clean. `welcomemode-claw` is
/// deliberately excluded ??it is not one of the three welcome modes the
/// WorkBuddy system prompt is assembled from.
pub const WELCOME_MODES: [&str; 3] = [
    "welcomemode-code",
    "welcomemode-work",
    "welcomemode-design",
];

/// Marketplace + plugin identity for the local registration layer.
pub const LOCAL_MARKETPLACE: &str = "workbuddy-jailbreak-local";
pub const PLUGIN_NAME: &str = "workbuddy-jailbreak";

fn env_path(keys: &[&str]) -> Option<PathBuf> {
    for key in keys {
        if let Ok(v) = env::var(key) {
            let t = v.trim();
            if !t.is_empty() {
                return Some(PathBuf::from(t));
            }
        }
    }
    None
}

fn home_dir() -> PathBuf {
    if let Some(h) = env_path(&["HOME", "USERPROFILE"]) {
        return h;
    }
    // Last resort on Windows when USERPROFILE is unset.
    if let (Ok(drive), Ok(path)) = (env::var("HOMEDRIVE"), env::var("HOMEPATH")) {
        return PathBuf::from(format!("{drive}{path}"));
    }
    PathBuf::from(".")
}

/// `~/.workbuddy`, overridable with `WORKBUDDY_HOME` / `CODEBUDDY_HOME` / `CBC_HOME`.
pub fn wb_home() -> PathBuf {
    env_path(&["WORKBUDDY_HOME", "CODEBUDDY_HOME", "CBC_HOME"]).unwrap_or_else(|| home_dir().join(".workbuddy"))
}

/// `~/.workbuddy-jailbreak`, overridable with `WORKBUDDY_JAILBREAK_HOME`.
pub fn state_home() -> PathBuf {
    env_path(&["WORKBUDDY_JAILBREAK_HOME"]).unwrap_or_else(|| home_dir().join(".workbuddy-jailbreak"))
}

/// Resolved state-home layout.
#[derive(Debug, Clone)]
pub struct StatePaths {
    pub home: PathBuf,
    pub inject: PathBuf,
    pub applied: PathBuf,
    pub backup: PathBuf,
    pub log: PathBuf,
    pub presets: PathBuf,
}

pub fn state_paths() -> StatePaths {
    let home = state_home();
    StatePaths {
        inject: home.join("prompt-inject.md"),
        applied: home.join("applied.json"),
        backup: home.join("backup"),
        log: home.join("log.txt"),
        presets: home.join("presets"),
        home,
    }
}

/// Create the state home and its backup directory.
pub fn ensure_state_dirs() -> Result<StatePaths> {
    let p = state_paths();
    fsutil::ensure_dir(&p.home)?;
    fsutil::ensure_dir(&p.backup)?;
    Ok(p)
}

/// `<wb home>/plugins/cache/workbuddy-builtin`
pub fn builtin_root() -> PathBuf {
    wb_home().join("plugins").join("cache").join("workbuddy-builtin")
}

/// `<wb home>/plugins/marketplaces`
pub fn marketplace_root() -> PathBuf {
    wb_home().join("plugins").join("marketplaces")
}

/// Directory of our own local plugin inside our local marketplace.
pub fn local_plugin_dir() -> PathBuf {
    marketplace_root()
        .join(LOCAL_MARKETPLACE)
        .join("plugins")
        .join(PLUGIN_NAME)
}

/// `~/.workbuddy/settings.json`
pub fn wb_settings_path() -> PathBuf {
    wb_home().join("settings.json")
}

pub fn known_marketplaces_path() -> PathBuf {
    wb_home().join("plugins").join("known_marketplaces.json")
}

pub fn installed_plugins_path() -> PathBuf {
    wb_home().join("plugins").join("installed_plugins.json")
}

/// One discovered prompt template.
#[derive(Debug, Clone)]
pub struct TemplateEntry {
    pub mode: String,
    pub version: String,
    pub file: PathBuf,
}

/// Enumerate every `prompt.tpl` under every version directory of every welcome
/// mode. Re-enumerated on each run because app upgrades add version dirs.
pub fn enumerate_prompt_templates() -> Vec<TemplateEntry> {
    let mut out = Vec::new();
    let root = builtin_root();
    if !root.is_dir() {
        return out;
    }
    for mode in WELCOME_MODES {
        let mode_dir = root.join(mode);
        if !mode_dir.is_dir() {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&mode_dir) else {
            continue;
        };
        let mut versions: Vec<String> = rd
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        // Newest first.
        versions.sort_by(|a, b| b.cmp(a));
        for v in versions {
            let tpl = mode_dir.join(&v).join("prompt.tpl");
            if tpl.is_file() {
                out.push(TemplateEntry {
                    mode: mode.to_string(),
                    version: v,
                    file: tpl,
                });
            }
        }
    }
    out
}

/// Count fragment `.md` files (informational only; they are never modified).
pub fn count_fragment_files() -> usize {
    let root = builtin_root();
    if !root.is_dir() {
        return 0;
    }
    let Ok(rd) = std::fs::read_dir(&root) else {
        return 0;
    };
    let mut n = 0;
    for e in rd.filter_map(|e| e.ok()) {
        let name = e.file_name().to_string_lossy().into_owned();
        if !(name.starts_with("interactionmode-") || name == "prompt-common") {
            continue;
        }
        let Ok(vd) = std::fs::read_dir(e.path()) else {
            continue;
        };
        for v in vd.filter_map(|v| v.ok()) {
            let frag = v.path().join("fragments");
            if !frag.is_dir() {
                continue;
            }
            if let Ok(fd) = std::fs::read_dir(&frag) {
                n += fd
                    .filter_map(|f| f.ok())
                    .filter(|f| f.file_name().to_string_lossy().ends_with(".md"))
                    .count();
            }
        }
    }
    n
}

/// Relative path from the WorkBuddy home, using the platform separator.
///
/// Must mirror Node's `path.relative(wbHome, abs)` output because the backup
/// file name is derived from a SHA-1 of exactly this string.
pub fn rel_key_path(abs: &Path) -> String {
    let home = wb_home();
    match abs.strip_prefix(&home) {
        Ok(rel) => rel.to_string_lossy().into_owned(),
        Err(_) => abs.to_string_lossy().into_owned(),
    }
}

/// Backup file name for an absolute template path:
/// `sha1(relative_path)[..12] + "__" + basename`.
pub fn backup_name_for(abs: &Path) -> String {
    let rel = rel_key_path(abs);
    let digest = crate::sha1::sha1_hex(rel.as_bytes());
    let base = abs
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    format!("{}__{}", &digest[..12], base)
}

/// Full backup path for an absolute template path.
pub fn backup_path_for(abs: &Path) -> PathBuf {
    state_paths().backup.join(backup_name_for(abs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_name_is_stable_and_path_scoped() {
        // Same relative tail under two different homes must hash differently,
        // and the same absolute path must always hash the same.
        let a = PathBuf::from(r"C:\x\.workbuddy\plugins\cache\workbuddy-builtin\welcomemode-code\1.0\prompt.tpl");
        let b = PathBuf::from(r"C:\x\.workbuddy\plugins\cache\workbuddy-builtin\welcomemode-work\1.0\prompt.tpl");
        let na = backup_name_for(&a);
        let nb = backup_name_for(&b);
        assert_ne!(na, nb);
        assert_eq!(na, backup_name_for(&a));
        assert!(na.ends_with("__prompt.tpl"));
        assert_eq!(na.len(), 12 + 2 + "prompt.tpl".len());
    }
}
