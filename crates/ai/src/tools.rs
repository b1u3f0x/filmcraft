//! The AI tools FilmCraft offers: two from the suite catalogue and one of its own.

use craft_ai_client::{AiClient, AppTools, ToolDesk};
use craft_ai_core::{AppId, CapabilityId, InputRole, Role, RoleId};
use craft_ai_native::shared::SharedStore;

/// The app id FilmCraft uses with craft-ai: consent and per-app choices are scoped by it.
pub const APP: &str = "filmcraft";

/// FilmCraft's tools, in the order `ai.status` lists them.
pub const TOOLS: [&str; 3] = ["generate-image", "generate-video", "animate-picture"];

/// FilmCraft's own tool: a clip from a start picture (and optionally an end picture).
pub const ANIMATE: &str = "animate-picture";

/// The label and capability of each tool, used when the AI client cannot say (no client at all).
pub(crate) fn fallback(id: &str) -> (&'static str, &'static str) {
    match id {
        "generate-image" => ("Generate images", "image.generate"),
        "generate-video" => ("Generate video", "video.generate"),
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

/// Declares `animate-picture` in the shared store once, so the launcher and AI setup can bind a
/// model to it. Does nothing when the store already has it (a declaration is never replaced).
///
/// # Errors
/// The sentence to show when the tool could not be declared.
pub(crate) fn ensure_animate(tools: &AppTools) -> Result<(), String> {
    if tools.role(ANIMATE).is_some() {
        return Ok(());
    }
    let shared = SharedStore::at_default_location().map_err(|e| e.to_string())?;
    let app = AppId::new(APP).map_err(|e| e.to_string())?;
    let client = AiClient::standard(app).map_err(|e| e.message)?;
    let desk = ToolDesk::new(client, shared, None);
    desk.register_tool(animate_role()?).map_err(|e| e.message)
}
