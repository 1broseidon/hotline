//! One link for the harnesses that can safely share a process.
//! Explicit paths preserve the existing nested modules and fixture paths.
#![allow(clippy::disallowed_methods, reason = "tests start processes freely")]

mod common;

#[path = "acp_compaction.rs"]
mod acp_compaction;
#[path = "acp_startup.rs"]
mod acp_startup;
#[path = "activity_line.rs"]
mod activity_line;
#[path = "call_threads.rs"]
mod call_threads_harness;
#[path = "desk.rs"]
mod desk_harness;
#[path = "folders.rs"]
mod folders;
#[path = "goal_refine.rs"]
mod goal_refine;
#[path = "list_sources.rs"]
mod list_sources;
#[path = "local_speech.rs"]
mod local_speech;
#[path = "loops.rs"]
mod loops;
#[path = "mcp.rs"]
mod mcp;
#[path = "permission_cards.rs"]
mod permission_cards;
#[path = "rig_upgrade.rs"]
mod rig_upgrade;
#[path = "schedule.rs"]
mod schedule;
#[path = "server_browser.rs"]
mod server_browser;
#[path = "steering.rs"]
mod steering;
#[path = "threads.rs"]
mod threads;
