//! The AI tools FilmCraft offers: two from the suite catalogue and two of its own.

use craft_ai_client::{AiClient, AppTools, ToolDesk};
use craft_ai_core::{AppId, CapabilityId, InputRole, Role, RoleId};
use craft_ai_native::shared::SharedStore;

/// The app id FilmCraft uses with craft-ai: consent and per-app choices are scoped by it.
pub const APP: &str = "filmcraft";

/// FilmCraft's tools, in the order `ai.status` lists them.
pub const TOOLS: [&str; 4] = ["generate-image", "generate-video", "animate-picture", "write"];

/// FilmCraft's own tool: a clip from a start picture (and optionally an end picture).
pub const ANIMATE: &str = "animate-picture";

/// FilmCraft's own tool: text from a prompt (Drama Studio's story and shot lists).
pub const WRITE: &str = "write";

/// The label and capability of each tool, used when the AI client cannot say (no client at all).
pub(crate) fn fallback(id: &str) -> (&'static str, &'static str) {
    match id {
        "generate-image" => ("Generate images", "image.generate"),
        "generate-video" => ("Generate video", "video.generate"),
        "write" => ("Write", "text.complete"),
        _ => ("Animate picture", "video.generate"),
    }
}

/// The `animate-picture` role: `video.generate` from a start picture and a prompt. A second
/// `Source` (the end frame) is optional, so it is not listed as an input every model must take.
///
/// # Errors
/// Only if one of the fixed ids is invalid, which the tests rule out.
pub fn animate_role() -> Result<Role, String> {
    Ok(Role {
        id: RoleId::new(ANIMATE).map_err(|e| e.to_string())?,
        label: "Animate picture".to_owned(),
        capability: CapabilityId::parse("video.generate").map_err(|e| e.to_string())?,
        inputs: vec![InputRole::Source, InputRole::Prompt],
    })
}

/// The `write` role: `text.complete` from a prompt.
///
/// # Errors
/// Only if one of the fixed ids is invalid, which the tests rule out.
pub fn write_role() -> Result<Role, String> {
    Ok(Role {
        id: RoleId::new(WRITE).map_err(|e| e.to_string())?,
        label: "Write".to_owned(),
        capability: CapabilityId::parse("text.complete").map_err(|e| e.to_string())?,
        inputs: vec![InputRole::Prompt],
    })
}

/// Declares FilmCraft's own tools (`animate-picture`, `write`) in the shared store once, so the
/// launcher and AI setup can bind a model to them. A tool the store already has is left as it is
/// (a declaration is never replaced).
///
/// # Errors
/// The sentence to show when a tool could not be declared.
pub(crate) fn ensure_own_tools(tools: &AppTools) -> Result<(), String> {
    let missing: Vec<Role> = [animate_role()?, write_role()?].into_iter().filter(|r| tools.role(r.id.as_str()).is_none()).collect();
    if missing.is_empty() {
        return Ok(());
    }
    let shared = SharedStore::at_default_location().map_err(|e| e.to_string())?;
    let app = AppId::new(APP).map_err(|e| e.to_string())?;
    let client = AiClient::standard(app).map_err(|e| e.message)?;
    let desk = ToolDesk::new(client, shared, None);
    for role in missing {
        desk.register_tool(role).map_err(|e| e.message)?;
    }
    Ok(())
}
