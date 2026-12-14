//! What made a generated file, kept beside it as `<file>.ai.json` (the project file is unchanged).

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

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
    pub aspect: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u32>,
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
