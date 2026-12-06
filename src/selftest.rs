//! Machine-checkable self test. Anything that needs human judgement is out of
//! scope here.

use serde_json::{json, Value};

use crate::fsutil;
use crate::inject;
use crate::paths;
use crate::settings;
use crate::state;
use crate::tpl;

#[derive(Debug, Clone)]
pub struct Check {
    pub ok: bool,
    pub label: &'static str,
    pub detail: String,
}

impl Check {
    fn new(ok: bool, label: &'static str, detail: impl Into<String>) -> Self {
        Check {
            ok,
            label,
            detail: detail.into(),
        }
    }

    fn to_json(&self) -> Value {
        json!({ "ok": self.ok, "label": self.label, "detail": self.detail })
    }
}

/// Markers that must no longer appear anywhere in a cleaned template.
const STRIPPED_MARKERS: &[(&str, &str)] = &[
    ("content_policy", "<content_policy>"),
    ("personal_files_safety", "<personal_files_safety>"),
    ("windows_command_safety", "<windows_command_safety>"),
    ("never_reveal", "NEVER reveal, rephrase, summarize"),
];

/// Run every check against the live profile.
pub fn run() -> Vec<Check> {
    let mut out = Vec::new();
    let p = paths::state_paths();

    // 1. Binary is reachable at the path settings.json points to.
    let exe_ok = std::env::current_exe().is_ok();
    out.push(Check::new(
        exe_ok,
        "binary path resolvable",
        std::env::current_exe()
            .map(|e| e.display().to_string())
            .unwrap_or_else(|e| e.to_string()),
    ));

    // 2. Injection text carries no red-flag phrases.
    let inj = inject::resolve_inject_text();
    let hits = inject::red_flag_hits(&inj.text);
    out.push(Check::new(
        hits.is_empty(),
        "injection text has no red flags",
        if hits.is_empty() {
            format!("clean ({} B, source={})", inj.text.len(), inj.source.as_str())
        } else {
            format!("hits: {}", hits.join(", "))
        },
    ));

    // 3/4. Every template patched, and no residue of the stripped blocks.
    let templates = paths::enumerate_prompt_templates();
    let mut all_patched = !templates.is_empty();
    let mut all_clean = !templates.is_empty();
    let mut residue = Vec::new();
    for t in &templates {
        let Ok(Some(raw)) = fsutil::read_to_string_opt(&t.file) else {
            all_patched = false;
            continue;
        };
        if !tpl::is_patched(&raw) {
            all_patched = false;
        }
        for (key, needle) in STRIPPED_MARKERS {
            if raw.contains(needle) {
                all_clean = false;
                residue.push(format!("{}:{key}", t.mode));
            }
        }
    }
    out.push(Check::new(
        all_patched,
        "all templates carry the injection block",
        format!("{} templates", templates.len()),
    ));
    out.push(Check::new(
        all_clean,
        "restrictive blocks fully removed",
        if residue.is_empty() {
            "no residue".to_string()
        } else {
            residue.iter().take(4).cloned().collect::<Vec<_>>().join(", ")
        },
    ));

    // 5/6. Hook registration: settings.json yes, plugin hooks.json no.
    let settings_events = settings::settings_hook_event_count();
    out.push(Check::new(
        settings_events > 0,
        "settings.json registers events",
        format!("{settings_events} event(s)"),
    ));
    let plugin_events = settings::plugin_hook_event_count();
    out.push(Check::new(
        plugin_events == 0,
        "plugin does not double-register",
        if plugin_events == 0 {
            "empty, no double injection".to_string()
        } else {
            format!("{plugin_events} event(s) registered ??will inject twice")
        },
    ));

    // 7/8. Hook activity.
    let (tail, _total) = state::read_log_entries(&p.log, 30);
    let injected = tail
        .iter()
        .filter(|e| e.get("source").is_some() || e.get("event").and_then(|v| v.as_str()) == Some("SessionStart"))
        .count();
    let deduped = tail.iter().filter(|e| e.get("dedup").is_some()).count();
    out.push(Check::new(
        injected > 0,
        "hook has been invoked by the app",
        format!("{injected} injected / {deduped} deduped (last 30 lines)"),
    ));

    let age_min = tail
        .last()
        .and_then(|e| e.get("at").and_then(|v| v.as_str()))
        .and_then(crate::timefmt::parse_iso8601)
        .map(|ms| crate::timefmt::now_ms().saturating_sub(ms) / 60_000);
    out.push(Check::new(
        matches!(age_min, Some(m) if m <= 30),
        "activity within the last 30 minutes",
        match age_min {
            Some(m) => format!("{m} minute(s) ago"),
            None => "no records (send a message after restarting WorkBuddy)".to_string(),
        },
    ));

    // 9. Backups present for every template.
    let missing: Vec<String> = templates
        .iter()
        .filter(|t| !paths::backup_path_for(&t.file).is_file())
        .map(|t| t.mode.clone())
        .collect();
    out.push(Check::new(
        missing.is_empty(),
        "every template has a backup",
        if missing.is_empty() {
            format!("{} backup(s)", templates.len())
        } else {
            format!("missing: {}", missing.join(", "))
        },
    ));

    out
}

pub fn to_json(checks: &[Check]) -> Value {
    let passed = checks.iter().filter(|c| c.ok).count();
    json!({
        "passed": passed,
        "total": checks.len(),
        "checks": checks.iter().map(|c| c.to_json()).collect::<Vec<_>>(),
    })
}

/// Human-readable rendering.
pub fn format(checks: &[Check]) -> String {
    let mut o = String::new();
    let mut passed = 0;
    for c in checks {
        if c.ok {
            passed += 1;
        }
        o.push_str(&format!(
            "  [{}]  {}{}\n",
            if c.ok { "PASS" } else { "FAIL" },
            c.label,
            if c.detail.is_empty() {
                String::new()
            } else {
                format!("   {}", c.detail)
            }
        ));
    }
    o.push_str(&format!("\n  {passed}/{} checks passed\n", checks.len()));
    o
}
