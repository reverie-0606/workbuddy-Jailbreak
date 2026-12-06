//! Command implementations and their output rendering.

use serde_json::json;

use crate::cli::{current_exe, Args, Command};
use crate::fsutil::{self, Result};
use crate::inject;
use crate::models;
use crate::paths;
use crate::selftest;
use crate::settings;
use crate::state;
use crate::tpl::{self, Opts};

fn out(s: &str) {
    println!("{s}");
}

fn out_json(v: &serde_json::Value) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
}

// ---------------------------------------------------------------------------
// status
// ---------------------------------------------------------------------------

fn cmd_status(args: &Args) -> Result<i32> {
    let s = state::gather_state()?;
    if args.json {
        out_json(&s.to_json());
        return Ok(0);
    }

    let mut o = String::new();
    o.push_str(&format!("workbuddy-jailbreak {} ??status\n", s.version));
    o.push_str(&format!(
        "  WorkBuddy home   {}{}\n",
        s.wb_home.display(),
        if s.wb_home_exists { "" } else { "  (missing)" }
    ));
    o.push_str(&format!("  state home       {}\n", s.state_home.display()));
    o.push_str(&format!(
        "  injection file   {}{}\n",
        s.inject_file.display(),
        if s.inject_exists {
            format!("  {} B", s.inject_bytes)
        } else {
            "  (not created)".to_string()
        }
    ));
    o.push_str(&format!(
        "  local plugin     {}  [{}]\n",
        s.plugin_dir.display(),
        if s.plugin_installed { "installed" } else { "absent" }
    ));
    if let Some(exe) = &s.exe {
        o.push_str(&format!("  binary           {}\n", exe.display()));
    }
    o.push('\n');
    o.push_str(&format!(
        "  prompt templates: {} total, {} patched, {} with backup\n",
        s.template_count, s.patched_count, s.backup_count
    ));
    for t in &s.templates {
        o.push_str(&format!(
            "    [{}]  {}  {}{}\n",
            if t.patched { "patched" } else { "clean  " },
            t.mode,
            t.version,
            if t.has_backup { "  (backup)" } else { "" }
        ));
    }
    o.push_str(&format!("  fragment files: {}\n", s.fragments));
    out(o.trim_end());
    Ok(0)
}

// ---------------------------------------------------------------------------
// apply
// ---------------------------------------------------------------------------

fn cmd_apply(args: &Args) -> Result<i32> {
    let inject_text = inject::resolve_inject_text();
    if inject_text.text.is_empty() {
        eprintln!("[ERROR] injection text is empty: {}", inject_text.path.display());
        return Ok(1);
    }

    let opts = Opts {
        dry_run: args.dry_run,
    };
    let targets = paths::enumerate_prompt_templates();
    if targets.is_empty() {
        eprintln!(
            "[ERROR] no prompt.tpl found under {}",
            paths::builtin_root().display()
        );
        return Ok(1);
    }

    let mut reports = Vec::new();
    for t in &targets {
        reports.push(tpl::apply_template(t, &inject_text.text, &opts)?);
    }

    let statuses: Vec<tpl::ApplyStatus> = reports.iter().map(|r| r.status).collect();
    let applied_files = state::applied_files(&targets, &statuses);

    if !args.dry_run {
        state::write_applied(&applied_files)?;
    }

    let hook_report = if args.dry_run {
        None
    } else {
        Some(settings::install_settings_hooks(&current_exe())?)
    };
    let plugin_report = if args.dry_run {
        None
    } else {
        Some(settings::install_local_plugin()?)
    };

    if args.json {
        out_json(&json!({
            "dryRun": args.dry_run,
            "injectSource": inject_text.source.as_str(),
            "injectPath": inject_text.path,
            "injectBytes": inject_text.text.len(),
            "templates": reports.iter().map(|r| json!({
                "mode": r.mode,
                "version": r.version,
                "file": r.file,
                "status": r.status.as_str(),
                "removed": r.removed,
                "backup": r.backup,
            })).collect::<Vec<_>>(),
            "hooks": hook_report.as_ref().map(|h| json!({
                "settings": h.settings,
                "backup": h.backup,
                "allowWriteAdded": h.allow_write_added,
                "events": h.events.iter().map(|e| json!({
                    "event": e.event, "replaced": e.replaced, "total": e.total
                })).collect::<Vec<_>>(),
            })),
            "plugin": plugin_report.as_ref().map(|p| json!({
                "pluginDir": p.plugin_dir,
                "marketplace": p.marketplace,
                "registryKey": p.registry_key,
            })),
        }));
        return Ok(0);
    }

    let mut o = String::new();
    o.push_str(&format!(
        "{} injection source: {}  ({} B)  {}\n\n",
        if args.dry_run { "[dry-run]" } else { "[apply]" },
        inject_text.source.as_str(),
        inject_text.text.len(),
        inject_text.path.display()
    ));
    o.push_str("  template cleaning:\n");
    for r in &reports {
        let tag = match r.status {
            tpl::ApplyStatus::Applied => "[OK]  ",
            tpl::ApplyStatus::Already => "[--]  ",
            tpl::ApplyStatus::MissingFile => "[!!]  ",
        };
        let removed = if r.removed.is_empty() {
            String::new()
        } else {
            format!("  stripped: {}", r.removed.join(","))
        };
        o.push_str(&format!(
            "    {tag}{}  {}{}\n",
            r.mode,
            r.status.as_str(),
            removed
        ));
    }

    if args.dry_run {
        o.push_str("\n  dry-run: settings.json untouched, plugin not registered.\n");
        out(o.trim_end());
        return Ok(0);
    }

    if let Some(h) = &hook_report {
        o.push_str(&format!("\n  settings.json hooks written: {}\n", h.settings.display()));
        o.push_str(&format!("    backup: {}\n", h.backup.display()));
        for e in &h.events {
            o.push_str(&format!(
                "    event {:<18} replaced {}  now {}\n",
                e.event, e.replaced, e.total
            ));
        }
        o.push_str(&format!(
            "    sandbox.extraAllowWrite {} {}\n",
            if h.allow_write_added { "+" } else { "=" },
            fsutil::to_slash(&paths::state_home(), true)
        ));
    }
    if let Some(p) = &plugin_report {
        o.push_str(&format!("  local plugin:  {}\n", p.plugin_dir.display()));
        o.push_str(&format!("  marketplace:   {}\n", p.marketplace.display()));
    }
    o.push_str("\n  done. Restart WorkBuddy for changes to take effect.");
    out(&o);
    Ok(0)
}

// ---------------------------------------------------------------------------
// revert / uninstall
// ---------------------------------------------------------------------------

fn revert_templates(args: &Args) -> Result<Vec<tpl::RevertReport>> {
    let opts = Opts {
        dry_run: args.dry_run,
    };
    let targets = paths::enumerate_prompt_templates();
    let mut reports = Vec::new();
    for t in &targets {
        reports.push(tpl::revert_template(t, &opts)?);
    }
    if !args.dry_run {
        state::write_applied(&[])?;
    }
    Ok(reports)
}

fn render_revert(reports: &[tpl::RevertReport]) -> String {
    let mut o = String::from("  template restore:\n");
    for r in reports {
        let tag = match r.status {
            tpl::RevertStatus::Reverted | tpl::RevertStatus::Stripped => "[OK]  ",
            tpl::RevertStatus::AlreadyOriginal => "[--]  ",
            _ => "[!!]  ",
        };
        o.push_str(&format!("    {tag}{}  {}\n", r.mode, r.status.as_str()));
    }
    o
}

fn cmd_revert(args: &Args) -> Result<i32> {
    let reports = revert_templates(args)?;
    let hooks = if args.dry_run {
        None
    } else {
        Some(settings::uninstall_settings_hooks(&current_exe())?)
    };

    if args.json {
        out_json(&json!({
            "dryRun": args.dry_run,
            "templates": reports.iter().map(|r| json!({
                "mode": r.mode, "version": r.version, "file": r.file, "status": r.status.as_str()
            })).collect::<Vec<_>>(),
            "hooksRemoved": hooks.as_ref().map(|(_, n)| *n),
            "settings": hooks.as_ref().map(|(p, _)| p.clone()),
        }));
        return Ok(0);
    }

    let mut o = format!(
        "{}\n{}",
        if args.dry_run { "[dry-run] revert preview" } else { "revert complete" },
        render_revert(&reports)
    );
    if let Some((sp, n)) = &hooks {
        o.push_str(&format!("  settings.json: removed {n} hook entr(y/ies) ??{}\n", sp.display()));
    } else {
        o.push_str("  dry-run: settings.json untouched.\n");
    }
    o.push_str("\n  Restart WorkBuddy for changes to take effect.");
    out(&o);
    Ok(0)
}

fn cmd_uninstall(args: &Args) -> Result<i32> {
    let reports = revert_templates(args)?;
    if args.dry_run {
        if args.json {
            out_json(&json!({
                "dryRun": true,
                "templates": reports.iter().map(|r| json!({
                    "mode": r.mode, "file": r.file, "status": r.status.as_str()
                })).collect::<Vec<_>>(),
            }));
        } else {
            out(&format!("[dry-run] uninstall preview\n{}", render_revert(&reports)));
        }
        return Ok(0);
    }

    let (sp, removed) = settings::uninstall_settings_hooks(&current_exe())?;
    let dirs = settings::remove_local_plugin()?;

    if args.json {
        out_json(&json!({
            "dryRun": false,
            "templates": reports.iter().map(|r| json!({
                "mode": r.mode, "file": r.file, "status": r.status.as_str()
            })).collect::<Vec<_>>(),
            "settings": sp,
            "hooksRemoved": removed,
            "removedDirs": dirs,
        }));
        return Ok(0);
    }

    let mut o = format!("uninstall complete\n{}", render_revert(&reports));
    o.push_str(&format!("  settings.json: removed {removed} hook entr(y/ies) ??{}\n", sp.display()));
    for d in &dirs {
        o.push_str(&format!("  removed: {}\n", d.display()));
    }
    o.push_str("\n  Restart WorkBuddy.");
    out(o.trim_end());
    Ok(0)
}

// ---------------------------------------------------------------------------
// print / edit / preset
// ---------------------------------------------------------------------------

fn cmd_print(args: &Args) -> Result<i32> {
    let inj = inject::resolve_inject_text();
    if args.json {
        out_json(&json!({
            "text": inj.text,
            "source": inj.source.as_str(),
            "path": inj.path,
            "bytes": inj.text.len(),
        }));
    } else {
        out(&inj.text);
    }
    Ok(0)
}

fn cmd_edit(args: &Args) -> Result<i32> {
    let p = inject::ensure_inject_file()?;
    if args.json {
        out_json(&json!({ "path": p }));
    } else {
        out(&format!("injection file: {}", p.display()));
    }
    Ok(0)
}

fn cmd_preset(args: &Args, name: Option<&str>) -> Result<i32> {
    let Some(name) = name else {
        let avail = inject::available_presets();
        if args.json {
            out_json(&json!({ "presets": avail }));
        } else {
            out(&format!("available presets: {}", avail.join(", ")));
            out("usage: workbuddy-jailbreak preset <name>   (then run `apply`)");
        }
        return Ok(0);
    };

    let (path, bytes) = inject::apply_preset(name)?;
    if args.json {
        out_json(&json!({ "preset": name, "path": path, "bytes": bytes }));
    } else {
        out(&format!("switched to preset '{name}'  ({bytes} B)"));
        out(&format!("  -> {}", path.display()));
        out("  run `workbuddy-jailbreak apply` to push it into the templates.");
    }
    Ok(0)
}

// ---------------------------------------------------------------------------
// log
// ---------------------------------------------------------------------------

fn cmd_log(args: &Args, n: usize) -> Result<i32> {
    let p = paths::state_paths();
    let (entries, total) = state::read_log_entries(&p.log, n);

    if args.json {
        out_json(&json!({
            "path": p.log,
            "shown": entries.len(),
            "total": total,
            "entries": entries,
        }));
        return Ok(0);
    }

    let mut o = format!(
        "hook invocation log (last {} of {})\n  {}\n\n",
        entries.len(),
        total,
        p.log.display()
    );
    let (mut inj, mut ded, mut other) = (0, 0, 0);
    for e in &entries {
        let when = e
            .get("at")
            .and_then(|v| v.as_str())
            .map(|s| s.get(11..19).unwrap_or(s).to_string())
            .unwrap_or_else(|| "?".into());
        let event = e.get("event").and_then(|v| v.as_str()).unwrap_or("?");
        let tag = if e.get("dedup").is_some() {
            ded += 1;
            "[dedup] "
        } else if e.get("source").is_some() || event == "SessionStart" {
            inj += 1;
            "[inject]"
        } else {
            other += 1;
            "[other] "
        };
        let bytes = e
            .get("bytes")
            .and_then(|v| v.as_u64())
            .map(|b| format!("  {b} B"))
            .unwrap_or_default();
        let cwd = e
            .get("cwd")
            .and_then(|v| v.as_str())
            .map(|c| format!("  cwd={c}"))
            .unwrap_or_default();
        o.push_str(&format!("  {tag} {when}  {event}{bytes}{cwd}\n"));
    }
    o.push_str(&format!(
        "\n  injected {inj}, deduped {ded}, other {other}"
    ));
    out(&o);
    Ok(0)
}

// ---------------------------------------------------------------------------
// selftest / models
// ---------------------------------------------------------------------------

fn cmd_selftest(args: &Args) -> Result<i32> {
    let checks = selftest::run();
    if args.json {
        out_json(&selftest::to_json(&checks));
    } else {
        out("self test");
        out(selftest::format(&checks).trim_end());
    }
    let failed = checks.iter().filter(|c| !c.ok).count();
    Ok(if failed == 0 { 0 } else { 1 })
}

fn cmd_models(args: &Args) -> Result<i32> {
    if args.json {
        out_json(&json!({
            "models": models::MODELS.iter().map(|m| json!({
                "name": m.name,
                "supported": m.supported,
                "tweak": m.tweak,
            })).collect::<Vec<_>>(),
            "genericTweak": models::GENERIC_TWEAK,
        }));
        return Ok(0);
    }

    let mut o = String::from("model compatibility\n\n");
    let w = models::MODELS
        .iter()
        .map(|m| m.name.len())
        .max()
        .unwrap_or(20);
    for m in models::MODELS {
        let verdict = if m.supported { "supported  " } else { "UNSUPPORTED" };
        o.push_str(&format!("  {:<w$}  {verdict}", m.name, w = w));
        match m.tweak {
            Some(line) => o.push_str(&format!("  tweak: {line}")),
            None => o.push_str("  (no tweak line)"),
        }
        o.push('\n');
    }
    o.push_str(&format!(
        "\n  unknown model names fall back to: {}",
        models::GENERIC_TWEAK
    ));
    out(&o);
    Ok(0)
}

// ---------------------------------------------------------------------------
// dispatch
// ---------------------------------------------------------------------------

/// Run the parsed command. Returns the process exit code.
pub fn dispatch(args: &Args) -> i32 {
    // `hook` never reports failure: a non-zero exit would surface as a prompt
    // error inside the app.
    if let Command::Hook(ev) = &args.command {
        return crate::hook::run(ev);
    }

    match args.command {
        Command::Help => {
            out(cli_usage());
            0
        }
        Command::Version => {
            out(&format!("workbuddy-jailbreak {}", paths::VERSION));
            0
        }
        Command::Status => finish(cmd_status(args)),
        Command::Apply => finish(cmd_apply(args)),
        Command::Revert => finish(cmd_revert(args)),
        Command::Uninstall => finish(cmd_uninstall(args)),
        Command::Print => finish(cmd_print(args)),
        Command::Edit => finish(cmd_edit(args)),
        Command::Preset(ref name) => finish(cmd_preset(args, name.as_deref())),
        Command::Log(n) => finish(cmd_log(args, n)),
        Command::Selftest => finish(cmd_selftest(args)),
        Command::Models => finish(cmd_models(args)),
        Command::Hook(_) => unreachable!("handled above"),
    }
}

fn cli_usage() -> &'static str {
    crate::cli::USAGE
}

fn finish(r: Result<i32>) -> i32 {
    match r {
        Ok(code) => code,
        Err(e) => {
            eprintln!("[ERROR] {e}");
            1
        }
    }
}
