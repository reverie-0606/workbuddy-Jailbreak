//! Hand-rolled argument parsing. No `clap` ??the surface is small and the
//! hot path (`hook`) must not pay for a parser.

use std::path::PathBuf;

pub const USAGE: &str = "\
workbuddy-jailbreak ??WorkBuddy prompt-template cleaner + hook context injector

USAGE:
  workbuddy-jailbreak <COMMAND> [OPTIONS]

COMMANDS:
  status                 Show profile state, template patch status, backups
  apply [--dry-run]      Clean templates, register hooks, install local plugin
  revert [--dry-run]     Restore templates from backups, remove hook entries
  uninstall [--dry-run]  revert + remove the local marketplace/plugin entirely
  print                  Print the active injection text
  edit                   Print the injection file path (creating it if needed)
  preset [NAME]          List presets, or switch the injection text to NAME
  log [N]                Show the last N hook invocations (default 20)
  selftest               Run machine-checkable self tests
  models                 Print the model compatibility table
  hook <EVENT>           Hook entry point: stdin event JSON -> stdout response

OPTIONS:
  --json                 Emit machine-readable JSON instead of text
  --dry-run              Preview only; write nothing
  -h, --help             Show this help
  -V, --version          Show the version

ENVIRONMENT:
  WORKBUDDY_HOME         Override the WorkBuddy profile directory
  WORKBUDDY_JAILBREAK_HOME          Override the state home (default ~/.workbuddy-jailbreak)
";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Status,
    Apply,
    Revert,
    Uninstall,
    Print,
    Edit,
    Preset(Option<String>),
    Log(usize),
    Selftest,
    Models,
    Hook(String),
    Help,
    Version,
}

#[derive(Debug, Clone)]
pub struct Args {
    pub command: Command,
    pub json: bool,
    pub dry_run: bool,
}

#[derive(Debug)]
pub struct ParseError(pub String);

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Parse `argv` (without the program name).
pub fn parse(argv: &[String]) -> Result<Args, ParseError> {
    let mut json = false;
    let mut dry_run = false;
    let mut positional: Vec<String> = Vec::new();

    for a in argv {
        match a.as_str() {
            "--json" => json = true,
            "--dry-run" | "--dryrun" => dry_run = true,
            "-h" | "--help" | "help" => {
                return Ok(Args {
                    command: Command::Help,
                    json,
                    dry_run,
                })
            }
            "-V" | "--version" | "version" => {
                return Ok(Args {
                    command: Command::Version,
                    json,
                    dry_run,
                })
            }
            s if s.starts_with("--") => {
                return Err(ParseError(format!("unknown option '{s}'")));
            }
            s => positional.push(s.to_string()),
        }
    }

    let Some(first) = positional.first().cloned() else {
        return Ok(Args {
            command: Command::Help,
            json,
            dry_run,
        });
    };

    let command = match first.as_str() {
        "status" => Command::Status,
        "apply" => Command::Apply,
        "revert" => Command::Revert,
        "uninstall" => Command::Uninstall,
        "print" => Command::Print,
        "edit" => Command::Edit,
        "selftest" => Command::Selftest,
        "models" => Command::Models,
        "preset" => Command::Preset(positional.get(1).cloned()),
        "log" => {
            let n = positional
                .get(1)
                .map(|s| s.parse::<usize>().unwrap_or(20))
                .unwrap_or(20);
            Command::Log(n.max(1))
        }
        "hook" => {
            let Some(ev) = positional.get(1).cloned() else {
                return Err(ParseError(
                    "hook requires an event name (UserPromptSubmit | SessionStart)".into(),
                ));
            };
            Command::Hook(ev)
        }
        other => return Err(ParseError(format!("unknown command '{other}'"))),
    };

    Ok(Args {
        command,
        json,
        dry_run,
    })
}

/// Absolute path of the running binary, used for the hook command string.
pub fn current_exe() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("workbuddy-jailbreak"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_basic_commands() {
        assert_eq!(parse(&v(&["status"])).unwrap().command, Command::Status);
        assert_eq!(parse(&v(&["apply"])).unwrap().command, Command::Apply);
        assert_eq!(parse(&v(&["revert"])).unwrap().command, Command::Revert);
        assert_eq!(parse(&v(&["uninstall"])).unwrap().command, Command::Uninstall);
        assert_eq!(parse(&v(&["print"])).unwrap().command, Command::Print);
        assert_eq!(parse(&v(&["edit"])).unwrap().command, Command::Edit);
        assert_eq!(parse(&v(&["selftest"])).unwrap().command, Command::Selftest);
        assert_eq!(parse(&v(&["models"])).unwrap().command, Command::Models);
    }

    #[test]
    fn flags_are_collected() {
        let a = parse(&v(&["apply", "--dry-run", "--json"])).unwrap();
        assert_eq!(a.command, Command::Apply);
        assert!(a.dry_run);
        assert!(a.json);

        let b = parse(&v(&["--json", "status"])).unwrap();
        assert_eq!(b.command, Command::Status);
        assert!(b.json);
        assert!(!b.dry_run);
    }

    #[test]
    fn hook_requires_event() {
        assert_eq!(
            parse(&v(&["hook", "UserPromptSubmit"])).unwrap().command,
            Command::Hook("UserPromptSubmit".into())
        );
        assert!(parse(&v(&["hook"])).is_err());
    }

    #[test]
    fn preset_and_log_take_optional_args() {
        assert_eq!(parse(&v(&["preset"])).unwrap().command, Command::Preset(None));
        assert_eq!(
            parse(&v(&["preset", "soft"])).unwrap().command,
            Command::Preset(Some("soft".into()))
        );
        assert_eq!(parse(&v(&["log"])).unwrap().command, Command::Log(20));
        assert_eq!(parse(&v(&["log", "5"])).unwrap().command, Command::Log(5));
        assert_eq!(parse(&v(&["log", "abc"])).unwrap().command, Command::Log(20));
    }

    #[test]
    fn no_args_and_help_show_usage() {
        assert_eq!(parse(&v(&[])).unwrap().command, Command::Help);
        assert_eq!(parse(&v(&["--help"])).unwrap().command, Command::Help);
        assert_eq!(parse(&v(&["-V"])).unwrap().command, Command::Version);
    }

    #[test]
    fn rejects_unknown() {
        assert!(parse(&v(&["frobnicate"])).is_err());
        assert!(parse(&v(&["status", "--nope"])).is_err());
    }
}
