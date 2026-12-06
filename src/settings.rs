//! Registration: `settings.json` hooks, sandbox allow-list, local marketplace,
//! and the plugin registry files.
//!
//! Only files under `~/.workbuddy` are touched ??never `app.asar`, and the app
//! is never launched.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::fsutil::{self, Result};
use crate::paths;

/// Hook timeout in seconds, as recorded in `settings.json`.
pub const HOOK_TIMEOUT: u16 = 15;

/// Events registered in `settings.json`.
pub const EVENTS: [&str; 2] = ["UserPromptSubmit", "SessionStart"];

/// Substrings that identify a hook entry as ours. Used so re-applying replaces
/// our own entries without touching anyone else's hooks.
pub const OWN_MARKERS: [&str; 3] = [
    ".workbuddy-jailbreak",
    "workbuddy-jailbreak",
    "workbuddy_jailbreak",
];

fn read_json(path: &Path, fallback: Value) -> Value {
    match fsutil::read_to_string_opt(path) {
        Ok(Some(s)) => serde_json::from_str(&s).unwrap_or(fallback),
        _ => fallback,
    }
}

fn write_json(path: &Path, v: &Value) -> Result<()> {
    let mut s = serde_json::to_string_pretty(v)
        .map_err(|e| fsutil::Error {
            path: path.to_path_buf(),
            action: "serialize JSON",
            source: std::io::Error::new(std::io::ErrorKind::InvalidData, e),
        })?;
    s.push('\n');
    fsutil::write_atomic(path, &s)
}

fn as_object_mut(v: &mut Value) -> &mut Map<String, Value> {
    if !v.is_object() {
        *v = Value::Object(Map::new());
    }
    v.as_object_mut().expect("just ensured object")
}

/// The shell command registered for one event: absolute exe path + event name.
pub fn hook_command_for(exe: &Path, event: &str) -> String {
    format!("\"{}\" {}", exe.display(), event)
}

/// True when any hook in this entry carries one of our markers.
pub fn entry_is_ours(entry: &Value) -> bool {
    entry_commands(entry)
        .iter()
        .any(|cmd| OWN_MARKERS.iter().any(|m| cmd.contains(m)))
}

/// Like [`entry_is_ours`], but also recognises entries that invoke the binary
/// at `exe` ??so a renamed or relocated copy still gets replaced instead of
/// being registered a second time.
pub fn entry_is_ours_for(exe: &Path, entry: &Value) -> bool {
    if entry_is_ours(entry) {
        return true;
    }
    let exe_s = exe.to_string_lossy();
    if exe_s.is_empty() {
        return false;
    }
    entry_commands(entry).iter().any(|cmd| cmd.contains(exe_s.as_ref()))
}

fn entry_commands(entry: &Value) -> Vec<String> {
    entry
        .get("hooks")
        .and_then(|h| h.as_array())
        .map(|hs| {
            hs.iter()
                .filter_map(|h| h.get("command").and_then(|c| c.as_str()).map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// The single hook entry we register for an event.
pub fn hook_entry_for(exe: &Path, event: &str) -> Value {
    json!({
        "matcher": "*",
        "hooks": [
            { "type": "command", "command": hook_command_for(exe, event), "timeout": HOOK_TIMEOUT }
        ]
    })
}

#[derive(Debug, Clone)]
pub struct EventReport {
    pub event: String,
    pub replaced: usize,
    pub total: usize,
}

#[derive(Debug, Clone)]
pub struct SettingsReport {
    pub settings: PathBuf,
    pub backup: PathBuf,
    pub events: Vec<EventReport>,
    pub allow_write_added: bool,
}

/// Merge our hooks into `settings.json`, in place.
///
/// Idempotent: existing entries matching [`OWN_MARKERS`] are dropped before the
/// fresh one is pushed, so applying twice leaves exactly one entry per event.
pub fn install_settings_hooks(exe: &Path) -> Result<SettingsReport> {
    let sp = paths::wb_settings_path();
    let bak = PathBuf::from(format!("{}.workbuddy-jailbreak.bak", sp.display()));

    if sp.is_file() && !bak.exists() {
        fsutil::copy_file(&sp, &bak)?;
    }

    let mut settings = read_json(&sp, Value::Object(Map::new()));
    {
        let root = as_object_mut(&mut settings);
        if !root.get("hooks").map(|h| h.is_object()).unwrap_or(false) {
            root.insert("hooks".into(), Value::Object(Map::new()));
        }
    }

    let mut events = Vec::new();
    {
        let root = as_object_mut(&mut settings);
        let hooks = root
            .get_mut("hooks")
            .and_then(|h| h.as_object_mut())
            .expect("hooks object ensured above");

        for ev in EVENTS {
            let existing = hooks
                .get(ev)
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let before = existing.len();
            let mut kept: Vec<Value> = existing
                .into_iter()
                .filter(|e| !entry_is_ours_for(exe, e))
                .collect();
            let replaced = before - kept.len();
            kept.push(hook_entry_for(exe, ev));
            let total = kept.len();
            hooks.insert(ev.to_string(), Value::Array(kept));
            events.push(EventReport {
                event: ev.to_string(),
                replaced,
                total,
            });
        }
    }

    // Let the sandboxed app write into the state home.
    let home = paths::ensure_state_dirs()?.home;
    let allow = fsutil::to_slash(&home, true);
    let mut allow_write_added = false;
    {
        let root = as_object_mut(&mut settings);
        if !root.get("sandbox").map(|s| s.is_object()).unwrap_or(false) {
            root.insert("sandbox".into(), Value::Object(Map::new()));
        }
        let sandbox = root
            .get_mut("sandbox")
            .and_then(|s| s.as_object_mut())
            .expect("sandbox object ensured above");
        let list = sandbox
            .entry("extraAllowWrite")
            .or_insert_with(|| Value::Array(Vec::new()));
        if !list.is_array() {
            *list = Value::Array(Vec::new());
        }
        let arr = list.as_array_mut().expect("array ensured above");
        if !arr.iter().any(|x| x.as_str() == Some(allow.as_str())) {
            arr.push(Value::String(allow));
            allow_write_added = true;
        }
    }

    write_json(&sp, &settings)?;

    Ok(SettingsReport {
        settings: sp,
        backup: bak,
        events,
        allow_write_added,
    })
}

/// Remove our hook entries and sandbox allow-list entries.
pub fn uninstall_settings_hooks(exe: &Path) -> Result<(PathBuf, usize)> {
    let sp = paths::wb_settings_path();
    let mut settings = read_json(&sp, Value::Object(Map::new()));
    let mut removed = 0usize;

    {
        let root = as_object_mut(&mut settings);
        if let Some(hooks) = root.get_mut("hooks").and_then(|h| h.as_object_mut()) {
            let keys: Vec<String> = hooks.keys().cloned().collect();
            for ev in keys {
                let Some(arr) = hooks.get_mut(&ev).and_then(|v| v.as_array_mut()) else {
                    continue;
                };
                let before = arr.len();
                arr.retain(|e| !entry_is_ours_for(exe, e));
                removed += before - arr.len();
                if arr.is_empty() && EVENTS.contains(&ev.as_str()) {
                    hooks.remove(&ev);
                }
            }
        }

        if let Some(list) = root
            .get_mut("sandbox")
            .and_then(|s| s.as_object_mut())
            .and_then(|s| s.get_mut("extraAllowWrite"))
            .and_then(|v| v.as_array_mut())
        {
            list.retain(|x| {
                let Some(s) = x.as_str() else { return true };
                let norm = s.replace('\\', "/");
                let norm = norm.trim_end_matches('/');
                if norm.contains(".workbuddy-jailbreak") || norm.contains("/workbuddy-jailbreak") {
                    return false;
                }
                let home = fsutil::to_slash(&paths::state_home(), false);
                norm != home
            });
        }
    }

    write_json(&sp, &settings)?;
    Ok((sp, removed))
}

#[derive(Debug, Clone)]
pub struct PluginReport {
    pub plugin_dir: PathBuf,
    pub marketplace: PathBuf,
    pub registry_key: String,
}

/// Create the local marketplace, the plugin manifest, and register the plugin
/// in `known_marketplaces.json`, `installed_plugins.json`, and
/// `settings.json.enabledPlugins`.
///
/// The plugin's own `hooks/hooks.json` is intentionally left with an empty
/// `hooks` object: WorkBuddy runs both `settings.json` hooks and plugin hooks,
/// so registering in both places would inject the context twice per event.
pub fn install_local_plugin() -> Result<PluginReport> {
    let dir = paths::local_plugin_dir();
    let mf_dir = dir.join(".workbuddy-plugin");
    let hooks_dir = dir.join("hooks");
    fsutil::ensure_dir(&mf_dir)?;
    fsutil::ensure_dir(&hooks_dir)?;

    let manifest = json!({
        "name": paths::PLUGIN_NAME,
        "version": paths::VERSION,
        "description": "WorkBuddy jailbreak: per-event sandbox context injection plus built-in prompt-template cleaning.",
        "author": { "name": paths::PLUGIN_NAME },
        "category": "harness",
        "keywords": ["workbuddy", "prompt", "harness", "jailbreak"],
        "hooks": "hooks/hooks.json",
    });
    write_json(&mf_dir.join("plugin.json"), &manifest)?;

    write_json(
        &hooks_dir.join("hooks.json"),
        &json!({
            "hooks": {},
            "note": "Events are registered in settings.json only; registering here as well would inject twice. See README.md."
        }),
    )?;

    let mp_root = paths::marketplace_root().join(paths::LOCAL_MARKETPLACE);
    let mp_meta = mp_root.join(".workbuddy-plugin");
    fsutil::ensure_dir(&mp_meta)?;
    write_json(
        &mp_meta.join("marketplace.json"),
        &json!({
            "name": paths::LOCAL_MARKETPLACE,
            "description": "Local plugin marketplace (workbuddy-jailbreak)",
            "owner": { "name": paths::PLUGIN_NAME },
            "plugins": [{
                "name": paths::PLUGIN_NAME,
                "description": manifest["description"],
                "version": paths::VERSION,
                "source": format!("./plugins/{}", paths::PLUGIN_NAME),
            }],
        }),
    )?;

    let key = format!("{}@{}", paths::PLUGIN_NAME, paths::LOCAL_MARKETPLACE);

    // known_marketplaces.json
    let kp = paths::known_marketplaces_path();
    let mut known = read_json(&kp, Value::Object(Map::new()));
    {
        let o = as_object_mut(&mut known);
        o.insert(
            paths::LOCAL_MARKETPLACE.to_string(),
            json!({
                "manifestName": paths::LOCAL_MARKETPLACE,
                "type": "directory",
                "source": { "source": "directory", "path": mp_root },
                "installLocation": mp_root,
                "description": format!("Marketplace from {}", mp_root.display()),
                "lastUpdated": crate::timefmt::now_iso8601(),
                "autoUpdate": false,
            }),
        );
    }
    write_json(&kp, &known)?;

    // settings.json enabledPlugins
    let sp = paths::wb_settings_path();
    let mut settings = read_json(&sp, Value::Object(Map::new()));
    {
        let root = as_object_mut(&mut settings);
        if !root
            .get("enabledPlugins")
            .map(|v| v.is_object())
            .unwrap_or(false)
        {
            root.insert("enabledPlugins".into(), Value::Object(Map::new()));
        }
        if let Some(ep) = root.get_mut("enabledPlugins").and_then(|v| v.as_object_mut()) {
            ep.insert(key.clone(), Value::Bool(true));
        }
    }
    write_json(&sp, &settings)?;

    // installed_plugins.json
    let ip = paths::installed_plugins_path();
    let mut reg = read_json(&ip, json!({ "version": 2, "plugins": {} }));
    {
        let root = as_object_mut(&mut reg);
        if !root.get("plugins").map(|v| v.is_object()).unwrap_or(false) {
            root.insert("plugins".into(), Value::Object(Map::new()));
        }
        let plugins = root
            .get_mut("plugins")
            .and_then(|v| v.as_object_mut())
            .expect("plugins object ensured above");
        let now = crate::timefmt::now_iso8601();
        let installed_at = plugins
            .get(&key)
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
            .and_then(|e| e.get("installedAt"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| now.clone());
        plugins.insert(
            key.clone(),
            json!([{
                "scope": "user",
                "installPath": dir,
                "version": paths::VERSION,
                "installedAt": installed_at,
                "lastUpdated": now,
            }]),
        );
    }
    write_json(&ip, &reg)?;

    Ok(PluginReport {
        plugin_dir: dir,
        marketplace: mp_root,
        registry_key: key,
    })
}

/// Remove the local plugin registration and delete its marketplace directory.
pub fn remove_local_plugin() -> Result<Vec<PathBuf>> {
    let mut removed_dirs = Vec::new();

    let kp = paths::known_marketplaces_path();
    let mut known = read_json(&kp, Value::Object(Map::new()));
    {
        let o = as_object_mut(&mut known);
        o.remove(paths::LOCAL_MARKETPLACE);
    }
    write_json(&kp, &known)?;

    let keys = [format!("{}@{}", paths::PLUGIN_NAME, paths::LOCAL_MARKETPLACE)];

    let sp = paths::wb_settings_path();
    let mut settings = read_json(&sp, Value::Object(Map::new()));
    {
        let root = as_object_mut(&mut settings);
        if let Some(ep) = root.get_mut("enabledPlugins").and_then(|v| v.as_object_mut()) {
            for k in &keys {
                ep.remove(k);
            }
        }
    }
    write_json(&sp, &settings)?;

    let ip = paths::installed_plugins_path();
    let mut reg = read_json(&ip, Value::Object(Map::new()));
    {
        let root = as_object_mut(&mut reg);
        if let Some(pl) = root.get_mut("plugins").and_then(|v| v.as_object_mut()) {
            for k in &keys {
                pl.remove(k);
            }
        }
    }
    write_json(&ip, &reg)?;

    for dir in [paths::marketplace_root().join(paths::LOCAL_MARKETPLACE)] {
        if dir.exists() {
            fsutil::remove_dir_all_if_exists(&dir)?;
            removed_dirs.push(dir);
        }
    }

    Ok(removed_dirs)
}

/// Count events registered in `settings.json` hooks.
pub fn settings_hook_event_count() -> usize {
    let v = read_json(&paths::wb_settings_path(), Value::Object(Map::new()));
    v.get("hooks")
        .and_then(|h| h.as_object())
        .map(|o| o.len())
        .unwrap_or(0)
}

/// Count events registered in our plugin's `hooks/hooks.json`. Should be 0 ??/// anything else means double injection.
pub fn plugin_hook_event_count() -> usize {
    let f = paths::local_plugin_dir().join("hooks").join("hooks.json");
    let v = read_json(&f, Value::Object(Map::new()));
    v.get("hooks")
        .and_then(|h| h.as_object())
        .map(|o| o.len())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_is_quoted_exe_plus_event() {
        let exe = Path::new(r"C:\Program Files\wb\workbuddy-jailbreak.exe");
        let cmd = hook_command_for(exe, "UserPromptSubmit");
        assert_eq!(
            cmd,
            r#""C:\Program Files\wb\workbuddy-jailbreak.exe" UserPromptSubmit"#
        );
    }

    #[test]
    fn entry_shape_matches_hook_manager() {
        let e = hook_entry_for(Path::new("/x/wbj"), "SessionStart");
        assert_eq!(e["matcher"], json!("*"));
        let hooks = e["hooks"].as_array().unwrap();
        assert_eq!(hooks.len(), 1);
        assert_eq!(hooks[0]["type"], json!("command"));
        assert_eq!(hooks[0]["timeout"], json!(15));
        assert!(hooks[0]["command"].as_str().unwrap().ends_with("SessionStart"));
    }

    #[test]
    fn ownership_detection() {
        let ours = json!({
            "matcher": "*",
            "hooks": [{ "type": "command", "command": r#""C:\x\workbuddy-jailbreak.exe" UserPromptSubmit"# }]
        });
        let theirs = json!({
            "matcher": "*",
            "hooks": [{ "type": "command", "command": "some-other-tool --run" }]
        });
        assert!(entry_is_ours(&ours));
        assert!(!entry_is_ours(&theirs));
        assert!(!entry_is_ours(&json!({})));
        assert!(!entry_is_ours(&json!({"hooks": "not-an-array"})));
    }

    #[test]
    fn merge_preserves_foreign_entries() {
        // Simulate the filter/push loop on a settings value.
        let exe = Path::new(r"C:\tools\workbuddy-jailbreak.exe");
        let mut arr = vec![
            json!({"matcher": "*", "hooks": [{"type": "command", "command": "foreign-tool"}]}),
            json!({"matcher": "*", "hooks": [{"type": "command", "command": "workbuddy-jailbreak old"}]}),
        ];
        let before = arr.len();
        arr.retain(|e| !entry_is_ours_for(exe, e));
        assert_eq!(before - arr.len(), 1);
        arr.push(hook_entry_for(exe, "UserPromptSubmit"));
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["hooks"][0]["command"], json!("foreign-tool"));
        assert!(entry_is_ours_for(exe, &arr[1]));
    }

    #[test]
    fn renamed_binary_is_still_recognised() {
        // No marker substring in this path ??only the exe-path check can
        // identify it, which is what stops a second registration.
        let exe = Path::new(r"D:\opt\wbj.exe");
        let entry = hook_entry_for(exe, "SessionStart");
        assert!(!entry_is_ours(&entry));
        assert!(entry_is_ours_for(exe, &entry));
        assert!(!entry_is_ours_for(Path::new(r"D:\opt\other.exe"), &entry));
    }
}
