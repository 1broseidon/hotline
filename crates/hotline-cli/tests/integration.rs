//! One link for the harnesses that can safely share a process.
//! Explicit paths preserve the existing nested modules and fixture paths.
#![allow(clippy::disallowed_methods, reason = "tests start processes freely")]

#[cfg(unix)]
mod common;

#[path = "browser_bench.rs"]
mod browser_bench;
#[path = "pair.rs"]
mod pair;
#[path = "relay.rs"]
mod relay;
#[path = "serve.rs"]
mod serve;
#[path = "serve_browser.rs"]
mod serve_browser;
#[path = "update.rs"]
mod update;
#[path = "voice_bench.rs"]
mod voice_bench;
