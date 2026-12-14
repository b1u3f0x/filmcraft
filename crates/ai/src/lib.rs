//! FilmCraft's AI layer, built on the shared Craft AI crates (native only; the web build has no AI).

/// The shared Craft AI core types, re-exported so FilmCraft code names one `craft-ai-core`.
pub use craft_ai_core as core;
