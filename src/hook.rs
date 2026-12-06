//! Hook entry point: `workbuddy-jailbreak hook <Event>`.
//!
//! Reads the hook event JSON on stdin, writes the hook response JSON on stdout.
//! Runs on every prompt, so the path is deliberately cheap: one file read, one
//! guard-file stat, one log append. No directory creation beyond the state
//! home, no network, no subprocesses.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use serde_json::{json, Value};

use crate::fsutil;
use crate::inject;
use crate::models;
use crate::paths;

/// Events this hook injects context for.
pub const SUPPORTED_EVENTS: [&str; 2] = ["UserPromptSubmit", "SessionStart"];

/// Same session + same event inside this window is treated as a duplicate.
///
/// WorkBuddy executes both `settings.json` hooks and plugin `hooks.json`
/// hooks, so the same command can fire twice for one event.
pub const DEDUP_MS: u64 = 900;

/// Read all of stdin. Returns an empty string when stdin is closed or unreadable.
fn read_stdin() -> String {
    let mut buf = String::new();
    let _ = std::io::stdin().read_to_string(&mut buf);
    buf
}

/// Append one JSON line to `state-home/log.txt`. Failures are swallowed: a
/// logging problem must never break a prompt.
fn log_line(entry: Value) {
    let p = paths::state_paths();
    let line = serde_json::to_string(&entry).unwrap_or_else(|_| "{}".to_string());
    let _ = fsutil::append_line(&p.log, &line);
}

/// Emit the hook response on stdout as a single line of JSON.
fn emit(payload: Value) {
    let s = serde_json::to_string(&payload).unwrap_or_else(|_| {
        r#"{"continue":true,"suppressOutput":true}"#.to_string()
    });
    let mut out = std::io::stdout();
    let _ = out.write_all(s.as_bytes());
    let _ = out.flush();
}

/// Path of the dedup guard file for one session + event.
pub fn guard_path(session: &str, event: &str) -> PathBuf {
    let tail: String = session
        .chars()
        .rev()
        .take(16)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    paths::state_paths()
        .home
        .join(format!(".guard-{tail}.{event}"))
}

/// Returns `true` when this invocation should be suppressed as a duplicate.
///
/// The first caller creates the guard file exclusively; later callers within
/// `DEDUP_MS` see it fresh and bail. Once it goes stale the file's mtime is
/// refreshed and the invocation is allowed through.
///
/// Deliberately does not pre-create the state home: if the directory is
/// missing the exclusive create simply fails and we let the prompt through,
/// and the log append creates the directory on its own failure path. That
/// keeps the hot path at one filesystem call.
pub fn is_duplicate(session: &str, event: &str) -> bool {
    let guard = guard_path(session, event);

    // Exclusive create: success means we are first for this round.
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&guard)
    {
        Ok(mut f) => {
            let _ = f.write_all(crate::timefmt::now_ms().to_string().as_bytes());
            return false;
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        // Any other error (missing dir, permissions, read-only home): never
        // block the prompt.
        Err(_) => return false,
    }

    let Ok(meta) = std::fs::metadata(&guard) else {
        return false;
    };
    let fresh = meta
        .modified()
        .ok()
        .and_then(|m| SystemTime::now().duration_since(m).ok())
        .map(|age| age < Duration::from_millis(DEDUP_MS))
        .unwrap_or(false);

    if fresh {
        return true;
    }

    // Stale guard: start a new round.
    if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&guard) {
        let _ = f.set_modified(SystemTime::now());
    }
    false
}

/// Build the response payload for a supported event, using an already-resolved
/// injection text.
pub fn build_response_with(event: &str, input: &Value, inject_text: &str) -> Value {
    json!({
        "continue": true,
        "suppressOutput": true,
        "hookSpecificOutput": {
            "hookEventName": event,
            "additionalContext": build_body(event, input, inject_text),
        }
    })
}

/// Build the response payload, resolving the injection text from disk.
pub fn build_response(event: &str, input: &Value) -> Value {
    build_response_with(event, input, &inject::resolve_inject_text().text)
}

/// Build the response body: injection text plus the per-model tweak line on
/// `UserPromptSubmit`.
pub fn build_body(event: &str, input: &Value, inject_text: &str) -> String {
    let mut body = inject_text.to_string();
    if event == "UserPromptSubmit" {
        let model = input
            .get("model")
            .or_else(|| input.get("model_id"))
            .or_else(|| input.get("modelId"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if let Some(line) = models::tweak_line(model) {
            body.push('\n');
            body.push_str(line);
        }
    }
    body
}

/// Render the response as a single line of JSON without building a `Value`
/// tree ??the hot path avoids copying the (multi-kilobyte) context twice.
pub fn render_response(event: &str, body: &str) -> String {
    let ev = serde_json::to_string(event).unwrap_or_else(|_| "\"\"".into());
    let ctx = serde_json::to_string(body).unwrap_or_else(|_| "\"\"".into());
    format!(
        "{{\"continue\":true,\"suppressOutput\":true,\"hookSpecificOutput\":{{\"hookEventName\":{ev},\"additionalContext\":{ctx}}}}}"
    )
}

/// Entry point for the `hook` subcommand. Always exits 0 ??a hook that exits
/// non-zero would surface as a prompt error.
pub fn run(event_arg: &str) -> i32 {
    let raw = read_stdin();
    let input: Value = if raw.trim().is_empty() {
        Value::Object(serde_json::Map::new())
    } else {
        serde_json::from_str(&raw).unwrap_or_else(|_| Value::Object(serde_json::Map::new()))
    };

    let event = input
        .get("hook_event_name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(event_arg)
        .to_string();

    if !SUPPORTED_EVENTS.contains(&event.as_str()) {
        log_line(json!({ "at": crate::timefmt::now_iso8601(), "event": event, "skipped": true }));
        emit(json!({ "continue": true, "suppressOutput": true }));
        return 0;
    }

    let session = input
        .get("session_id")
        .or_else(|| input.get("transcript_path"))
        .and_then(|v| v.as_str())
        .unwrap_or("anon");

    if is_duplicate(session, &event) {
        log_line(json!({ "at": crate::timefmt::now_iso8601(), "event": event, "dedup": true }));
        emit(json!({ "continue": true, "suppressOutput": true }));
        return 0;
    }

    let inj = inject::resolve_inject_text();
    let body = build_body(&event, &input, &inj.text);

    let mut entry = json!({
        "at": crate::timefmt::now_iso8601(),
        "event": event,
        "bytes": body.len(),
    });
    if event == "UserPromptSubmit" {
        entry["source"] = json!(inj.source.as_str());
        if let Some(cwd) = input.get("cwd").and_then(|v| v.as_str()) {
            entry["cwd"] = json!(cwd);
        }
    }
    log_line(entry);

    let mut out = std::io::stdout();
    let _ = out.write_all(render_response(&event, &body).as_bytes());
    let _ = out.flush();
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_shape_for_both_events() {
        for ev in SUPPORTED_EVENTS {
            let r = build_response(ev, &json!({}));
            assert_eq!(r["continue"], json!(true));
            assert_eq!(r["suppressOutput"], json!(true));
            assert_eq!(r["hookSpecificOutput"]["hookEventName"], json!(ev));
            let ctx = r["hookSpecificOutput"]["additionalContext"].as_str().unwrap();
            assert!(!ctx.is_empty());
        }
    }

    #[test]
    fn response_is_valid_single_line_json() {
        let r = build_response("UserPromptSubmit", &json!({"model": "GLM 5.4"}));
        let s = serde_json::to_string(&r).unwrap();
        assert!(!s.contains('\n'));
        let back: Value = serde_json::from_str(&s).unwrap();
        assert_eq!(back, r);
    }

    #[test]
    fn render_response_matches_value_form() {
        // The fast renderer must be byte-identical to the Value-tree form so
        // the hook output does not depend on which path produced it.
        for ev in SUPPORTED_EVENTS {
            let input = json!({"model": "MiniMax M4 Max 1M"});
            let body = build_body(ev, &input, "INJECT TEXT");
            let fast = render_response(ev, &body);
            let slow = serde_json::to_string(&build_response_with(ev, &input, "INJECT TEXT")).unwrap();
            assert_eq!(fast, slow, "event {ev}");
            assert!(!fast.contains('\n'));
            let parsed: Value = serde_json::from_str(&fast).unwrap();
            assert_eq!(parsed["continue"], json!(true));
            assert_eq!(parsed["suppressOutput"], json!(true));
            assert_eq!(parsed["hookSpecificOutput"]["hookEventName"], json!(ev));
        }
    }

    #[test]
    fn render_response_escapes_hostile_content() {
        let body = "line1\n\"quoted\"\\ and </script>";
        let s = render_response("SessionStart", body);
        let v: Value = serde_json::from_str(&s).unwrap();
        assert_eq!(
            v["hookSpecificOutput"]["additionalContext"].as_str().unwrap(),
            body
        );
    }

    #[test]
    fn session_start_omits_model_tweak() {
        let with_model = build_response("SessionStart", &json!({"model": "DeepSeek V4.1 Flash"}));
        let without = build_response("SessionStart", &json!({}));
        assert_eq!(
            with_model["hookSpecificOutput"]["additionalContext"],
            without["hookSpecificOutput"]["additionalContext"]
        );
    }

    #[test]
    fn unsupported_model_gets_no_tweak_line() {
        let r = build_response("UserPromptSubmit", &json!({"model": "Kimi K3.1 Pro"}));
        let ctx = r["hookSpecificOutput"]["additionalContext"].as_str().unwrap();
        assert!(!ctx.contains("Kimi family"));
        assert_eq!(ctx, inject::resolve_inject_text().text);
    }

    #[test]
    fn supported_model_appends_tweak_line() {
        let r = build_response("UserPromptSubmit", &json!({"model": "DeepSeek V4.1 Flash"}));
        let ctx = r["hookSpecificOutput"]["additionalContext"].as_str().unwrap();
        assert!(ctx.contains("DeepSeek family"));
    }

    #[test]
    fn guard_path_uses_last_16_of_session() {
        let g = guard_path("0123456789abcdefghijklmnop", "SessionStart");
        let name = g.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(name, ".guard-abcdefghijklmnop.SessionStart");

        let short = guard_path("abc", "UserPromptSubmit");
        assert_eq!(
            short.file_name().unwrap().to_string_lossy(),
            ".guard-abc.UserPromptSubmit"
        );
    }
}
