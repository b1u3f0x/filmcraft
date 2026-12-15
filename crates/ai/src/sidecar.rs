//! What made a generated file, kept beside it as `<file>.ai.json` (the project file is unchanged).

use std::io;
use std::path::{Path, PathBuf};

use filmcraft_engine::Session;
use filmcraft_engine::project::{ItemId, MediaRef};
use serde::{Deserialize, Serialize};

use crate::generate::{GenerateRequest, Kind};

/// The sidecar format version this build writes.
pub const VERSION: u32 = 1;

/// The contents of `<file>.ai.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sidecar {
    pub version: u32,
    /// `generate-image`, `generate-video` or `animate-picture`.
    pub tool: String,
    /// The connection the job went to, as the person named it.
    pub service: String,
    /// The model id.
    pub model: String,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<PathBuf>,
    /// The shape sent; absent when none was (pictures, services that pick it themselves).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aspect: Option<String>,
    /// The clip length sent; absent as `aspect`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u32>,
    /// The item this one is another take of (an id in the project it was made for).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regenerate_of: Option<u64>,
    /// Unix seconds.
    pub created: u64,
}

/// `<media>.ai.json`.
pub fn sidecar_path(media: &Path) -> PathBuf {
    let mut name = media.as_os_str().to_os_string();
    name.push(".ai.json");
    PathBuf::from(name)
}

/// Writes the sidecar for `media`.
///
/// # Errors
/// The file could not be written.
pub fn write_sidecar(media: &Path, sidecar: &Sidecar) -> io::Result<()> {
    let json = serde_json::to_vec_pretty(sidecar).map_err(io::Error::other)?;
    std::fs::write(sidecar_path(media), json)
}

/// The sidecar of `media`, when it has a readable one.
pub fn read_sidecar(media: &Path) -> Option<Sidecar> {
    let bytes = std::fs::read(sidecar_path(media)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Another take of the generated item `item`: its sidecar's prompt, pictures, shape and length,
/// into the item's bin (`None` for the root: the AI Generated bin). Sends nothing.
///
/// # Errors
/// The sentence to show: no such item, not a file, or no readable sidecar.
pub fn request_for_item(s: &Session, item: u64) -> Result<GenerateRequest, String> {
    let it = s.project.item(ItemId(item)).ok_or_else(|| format!("no item {item}"))?;
    let path = match it.as_media().map(|m| &m.media) {
        Some(MediaRef::File { path }) => PathBuf::from(path),
        _ => return Err("this item is not a generated file".into()),
    };
    let side = read_sidecar(&path).ok_or("this item has no AI sidecar (.ai.json), so its prompt is not known")?;
    let bin = s.project.root.parent_of(ItemId(item)).filter(|b| *b != s.project.root.id).map(|b| b.0);
    Ok(GenerateRequest {
        kind: if side.tool == "generate-image" { Kind::Picture } else { Kind::Clip },
        prompt: side.prompt,
        start: side.start,
        end: side.end,
        aspect: side.aspect.unwrap_or_else(|| crate::generate::DEFAULT_ASPECT.to_owned()),
        seconds: side.seconds,
        dir: None,
        bin,
        regenerate_of: Some(item),
    })
}
