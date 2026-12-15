//! The stage commands (`drama.story`, `drama.splitEpisodes`, …) and the poller that saves their
//! results.

use filmcraft_engine::Session;
use filmcraft_engine::commands::CommandSpec;

/// The stage commands; each later task adds its own.
pub fn commands() -> Vec<CommandSpec> {
    Vec::new()
}

/// Runs each frame: settles finished stage jobs.
pub fn poll(s: &mut Session) {
    crate::state::check_epoch(s);
}
