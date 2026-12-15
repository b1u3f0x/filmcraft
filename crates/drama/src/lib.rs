//! FilmCraft's Drama Studio (native only; the web build has no AI): a series kept in plain JSON
//! and media files beside the project, built stage by stage into an editable sequence.

mod commands;
pub mod library;
pub mod model;
pub mod prompts;
pub mod stages;
mod state;
pub mod store;

use std::sync::Once;

pub use commands::{commands, stages as stage_states};
pub use state::{DramaState, PendingRef, PendingStage, RefTarget, approve, can_run, mark_changed, open_series, save_open, state};

/// Adds the `drama.*` commands and the drama poller to the engine. Call it at the top of `main`,
/// after `filmcraft_ai::install()`. Calling it again does nothing.
pub fn install() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        if let Err(why) = filmcraft_engine::commands::register_extra(commands()) {
            log::error!("Drama: the drama.* commands could not be added: {why}");
        }
        filmcraft_engine::register_poller(stages::poll);
    });
}
