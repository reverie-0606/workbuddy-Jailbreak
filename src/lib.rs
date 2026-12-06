//! workbuddy-jailbreak ??WorkBuddy prompt-template cleaner, hook context
//! injector, and local plugin registrar.
//!
//! Pure Rust, single binary. Dependencies: `serde` and `serde_json` only.

pub mod cli;
pub mod commands;
pub mod fsutil;
pub mod hook;
pub mod inject;
pub mod models;
pub mod paths;
pub mod selftest;
pub mod settings;
pub mod sha1;
pub mod state;
pub mod timefmt;
pub mod tpl;
