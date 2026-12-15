//! FilmCraft's AI layer, built on the shared Craft AI crates (native only; the web build has no AI).

pub mod budget;
mod commands;
pub mod generate;
pub mod seedance;
pub mod sidecar;
mod state;
mod tools;
pub mod write;

use std::sync::Once;

use filmcraft_engine::Session;

/// The shared Craft AI core types, re-exported so FilmCraft code names one `craft-ai-core`.
pub use craft_ai_core as core;

pub use budget::{Budget, Caller, Reservation, Work, budget_path, data_dir, set_data_dir_for_tests, today, work_for};
pub use commands::commands;
pub use generate::{GenerateRequest, Kind, PendingJob, PlanView, WAIT_IDLE_LIMIT, has_pending, wait_idle};
pub use sidecar::{Sidecar, read_sidecar, request_for_item};
pub use state::{AiState, OpenGenerate, factory, set_factory_for_tests, state};
pub use tools::{ANIMATE, APP, TOOLS, WRITE, animate_role, write_role};

/// Adds the `ai.*` commands and the AI poller to the engine. Call it at the top of `main`, before
/// anything reads the command registry. Calling it again does nothing.
pub fn install() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        if let Err(why) = filmcraft_engine::commands::register_extra(commands()) {
            log::error!("AI: the ai.* commands could not be added: {why}");
        }
        filmcraft_engine::register_poller(poll);
    });
}

/// Runs each frame: imports finished generate jobs (see [`generate::poll`]).
pub fn poll(s: &mut Session) {
    generate::poll(s);
}
