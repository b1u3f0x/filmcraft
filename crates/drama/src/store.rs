//! Where a series lives: `<project folder>/<project name>.drama/series.json` and its media folders.

use std::fs;
use std::path::{Path, PathBuf};

use crate::model::Series;

pub use crate::model::VERSION;

/// The media folders every series folder has.
pub const FOLDERS: [&str; 3] = ["characters", "locations", "voices"];

const FILE: &str = "series.json";

/// The series folder of the project saved at `project_file`: beside it, named after it.
pub fn folder_for(project_file: &Path) -> PathBuf {
    let stem = project_file.file_stem().map_or_else(|| "Untitled".into(), |s| s.to_string_lossy().into_owned());
    project_file.with_file_name(format!("{stem}.drama"))
}

/// Reads the series in `folder`.
///
/// # Errors
/// A sentence to show: no file, unreadable, not a series, or written by a newer FilmCraft.
pub fn load(folder: &Path) -> Result<Series, String> {
    let path = folder.join(FILE);
    let bytes = fs::read(&path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| format!("{} is not a drama series: {e}", path.display()))?;
    let version = value.get("version").and_then(serde_json::Value::as_u64).unwrap_or(0);
    if version > u64::from(VERSION) {
        return Err(format!("{} was saved by a newer FilmCraft (series version {version}); update FilmCraft to open it", path.display()));
    }
    serde_json::from_value(value).map_err(|e| format!("{} is not a drama series: {e}", path.display()))
}

/// Writes `series` into `folder`, making the folder and its media folders when missing. The old
/// file stays whole until the new one is complete.
///
/// # Errors
/// A sentence to show when the folder or file could not be written.
pub fn save(folder: &Path, series: &Series) -> Result<(), String> {
    for sub in FOLDERS {
        let dir = folder.join(sub);
        fs::create_dir_all(&dir).map_err(|e| format!("Could not make the folder {}: {e}", dir.display()))?;
    }
    let bytes = serde_json::to_vec_pretty(series).map_err(|e| format!("Could not write the series: {e}"))?;
    let path = folder.join(FILE);
    let tmp = folder.join(format!("{FILE}.{}.tmp", std::process::id()));
    let written = fs::File::create(&tmp).and_then(|mut f| {
        use std::io::Write;
        f.write_all(&bytes)?;
        f.sync_all()
    });
    let done = written.and_then(|()| fs::rename(&tmp, &path));
    if let Err(e) = done {
        let _ = fs::remove_file(&tmp);
        return Err(format!("Could not save {}: {e}", path.display()));
    }
    Ok(())
}

/// `s` as a file or id name: path and reserved characters become `_`; empty becomes `untitled`.
pub fn safe_name(s: &str) -> String {
    let cleaned: String =
        s.trim().chars().map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '_' } else { c }).collect();
    let cleaned = cleaned.trim_matches(|c: char| c == '.' || c.is_whitespace()).to_owned();
    if cleaned.is_empty() { "untitled".to_owned() } else { cleaned }
}
