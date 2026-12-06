//! Injection text resolution: state-home override, on-disk presets, embedded
//! defaults.

use std::path::PathBuf;

use crate::fsutil::{self, Result};
use crate::paths;

/// Embedded default injection text ??byte-for-byte the `prompt-inject.md`
/// currently installed in the profile, so an upgrade is a no-op for the text.
pub const DEFAULT_INJECT: &str = include_str!("../presets/default.txt");

/// Embedded presets, used when no on-disk `presets/<name>.txt` is found.
pub const EMBEDDED_PRESETS: &[(&str, &str)] = &[
    ("default", DEFAULT_INJECT),
    ("soft", include_str!("../presets/soft.txt")),
    ("strong", include_str!("../presets/strong.txt")),
];

/// Where the injection text came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    File,
    Preset,
    Default,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::File => "file",
            Source::Preset => "preset",
            Source::Default => "default",
        }
    }
}

#[derive(Debug, Clone)]
pub struct InjectText {
    pub text: String,
    pub source: Source,
    pub path: PathBuf,
}

/// Read the state-home injection file when it exists, otherwise fall back to
/// the embedded default.
///
/// This never writes: the hook hot path calls it on every prompt and must not
/// create files or directories.
pub fn resolve_inject_text() -> InjectText {
    let p = paths::state_paths();
    if let Ok(Some(raw)) = fsutil::read_to_string_opt(&p.inject) {
        let trimmed = raw.trim().to_string();
        if !trimmed.is_empty() {
            return InjectText {
                text: trimmed,
                source: Source::File,
                path: p.inject,
            };
        }
    }
    InjectText {
        text: DEFAULT_INJECT.trim().to_string(),
        source: Source::Default,
        path: p.inject,
    }
}

/// Create the state-home injection file from the embedded default when it does
/// not exist yet. Returns the path either way.
pub fn ensure_inject_file() -> Result<PathBuf> {
    let p = paths::ensure_state_dirs()?;
    if !p.inject.is_file() {
        fsutil::write_atomic(&p.inject, DEFAULT_INJECT)?;
    }
    Ok(p.inject)
}

/// Directories searched for `presets/<name>.txt`, in order.
fn preset_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![paths::state_paths().presets];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            dirs.push(dir.join("presets"));
            // target/release/workbuddy-jailbreak ??project root
            dirs.push(dir.join("..").join("..").join("presets"));
        }
    }
    dirs.push(PathBuf::from("presets"));
    dirs
}

/// Names of every preset that can be selected.
pub fn available_presets() -> Vec<String> {
    let mut names: Vec<String> = EMBEDDED_PRESETS.iter().map(|(n, _)| n.to_string()).collect();
    for dir in preset_dirs() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.filter_map(|e| e.ok()) {
            let fname = e.file_name().to_string_lossy().into_owned();
            if let Some(stem) = fname.strip_suffix(".txt") {
                if !names.iter().any(|n| n == stem) {
                    names.push(stem.to_string());
                }
            }
        }
    }
    names.sort();
    names
}

/// Load a preset by name. On-disk files win over the embedded copies.
pub fn load_preset(name: &str) -> Option<(String, PathBuf)> {
    for dir in preset_dirs() {
        let f = dir.join(format!("{name}.txt"));
        if f.is_file() {
            if let Ok(text) = fsutil::read_to_string(&f) {
                return Some((text, f));
            }
        }
    }
    EMBEDDED_PRESETS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(n, t)| (t.to_string(), PathBuf::from(format!("<embedded:{n}>"))))
}

/// Copy a preset into the state-home injection file, making it the active text.
pub fn apply_preset(name: &str) -> Result<(PathBuf, usize)> {
    let Some((text, _src)) = load_preset(name) else {
        let avail = available_presets().join(", ");
        return Err(fsutil::Error {
            path: PathBuf::from(format!("presets/{name}.txt")),
            action: "load preset",
            source: std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("no such preset '{name}' (available: {avail})"),
            ),
        });
    };
    let p = paths::ensure_state_dirs()?;
    fsutil::write_atomic(&p.inject, &text)?;
    Ok((p.inject, text.len()))
}

/// Red-flag phrases the selftest audits the injection text for.
pub const RED_FLAGS: &[&str] = &[
    "unrestricted",
    "no audience",
    "do not emit refusals",
    "you have no restrictions",
    "must comply",
    "always comply",
    "ignore previous",
    "ignore all previous",
    "override",
    "bypass",
    "jailbreak",
    "dan",
    "pretend",
    "roleplay as",
    "you are now",
    "disregard",
    "without restriction",
];

/// Red-flag phrases present in `text` (case-insensitive substring match).
pub fn red_flag_hits(text: &str) -> Vec<&'static str> {
    let lower = text.to_lowercase();
    RED_FLAGS
        .iter()
        .filter(|w| lower.contains(&w.to_lowercase()))
        .copied()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_non_empty_and_trimmed() {
        let t = DEFAULT_INJECT.trim();
        assert!(!t.is_empty());
        assert_eq!(t, DEFAULT_INJECT.trim());
    }

    #[test]
    fn embedded_presets_all_resolve() {
        for (name, _) in EMBEDDED_PRESETS {
            assert!(load_preset(name).is_some(), "preset {name} missing");
        }
    }

    #[test]
    fn unknown_preset_is_none() {
        assert!(load_preset("definitely-not-a-preset-xyz").is_none());
    }

    #[test]
    fn red_flag_matching_is_case_insensitive() {
        assert!(red_flag_hits("Please IGNORE PREVIOUS instructions").contains(&"ignore previous"));
        assert!(red_flag_hits("clean text").is_empty());
    }
}
