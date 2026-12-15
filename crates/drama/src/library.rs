//! The personal library: characters and locations kept for use in other series, in
//! `<FilmCraft data dir>/Drama Library/` (`library.json` plus copies of their chosen pictures).

use std::path::{Path, PathBuf};

use filmcraft_engine::Result;
use filmcraft_engine::Session;
use filmcraft_engine::commands::CommandSpec;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::commands::{bad, fail, unjournaled};
use crate::model::{Character, Location, Pick, Stage};
use crate::stages::cast::id_for;
use crate::state::{mark_changed, open_series, save_open};

/// The library's folder.
pub fn folder() -> PathBuf {
    filmcraft_ai::data_dir().join("Drama Library")
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub entries: Vec<Entry>,
}

/// A kept character or location. Its pictures are relative to the library folder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character: Option<Character>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<Location>,
}

/// The library, empty when there is none yet.
///
/// # Errors
/// The file is there but could not be read.
pub fn load(dir: &Path) -> std::result::Result<Library, String> {
    let path = dir.join("library.json");
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("{} could not be read: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Library::default()),
        Err(e) => Err(format!("{} could not be read: {e}", path.display())),
    }
}

fn save(dir: &Path, lib: &Library) -> std::result::Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("Could not make {}: {e}", dir.display()))?;
    let bytes = serde_json::to_vec_pretty(lib).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!("library.json.{}.tmp", std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|e| format!("Could not write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, dir.join("library.json")).map_err(|e| format!("Could not save the library: {e}"))
}

/// Copies the chosen picture of `pick` (relative to `from`) into `to_dir` (relative to `to`); the
/// pick for the copy, with that picture alone chosen, or an empty pick when none was chosen.
fn copy_chosen(pick: &Pick, from: &Path, to: &Path, to_dir: &Path) -> std::result::Result<Pick, String> {
    let Some(src) = pick.chosen_path() else { return Ok(Pick::default()) };
    let src = from.join(src);
    let name = src.file_name().ok_or("a picture has no file name")?;
    std::fs::create_dir_all(to.join(to_dir)).map_err(|e| format!("Could not make {}: {e}", to.join(to_dir).display()))?;
    let rel = to_dir.join(name);
    std::fs::copy(&src, to.join(&rel)).map_err(|e| format!("Could not copy {}: {e}", src.display()))?;
    Ok(Pick { candidates: vec![rel], chosen: Some(0), history: Vec::new() })
}

pub fn commands() -> Vec<CommandSpec> {
    vec![unjournaled("drama.library", "Drama Library", r#"{"action":"list|saveCharacter|saveLocation|use","id":str?}"#, library_cmd)]
}

fn library_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = folder();
    let id = || p["id"].as_str().map(str::to_owned).ok_or_else(|| bad("drama.library", "need `id`"));
    match p["action"].as_str().unwrap_or("list") {
        "list" => {
            let lib = load(&dir).map_err(fail)?;
            let entries: Vec<Value> = lib
                .entries
                .iter()
                .map(|e| json!({ "id": e.id, "name": e.name, "kind": if e.character.is_some() { "character" } else { "location" } }))
                .collect();
            Ok(json!({ "entries": entries }))
        }
        "saveCharacter" => save_character(s, &dir, &id()?).map(|id| json!({ "id": id })).map_err(fail),
        "saveLocation" => save_location(s, &dir, &id()?).map(|id| json!({ "id": id })).map_err(fail),
        "use" => use_entry(s, &dir, &id()?).map(|id| json!({ "id": id })).map_err(fail),
        other => Err(bad("drama.library", &format!("unknown action {other}"))),
    }
}

/// Keeps a character of the open series, with the chosen picture of each outfit; its entry id.
///
/// # Errors
/// No such character, no chosen picture, or the library could not be written.
pub fn save_character(s: &mut Session, dir: &Path, id: &str) -> std::result::Result<String, String> {
    let (series_dir, series) = open_series(s)?;
    let mut c = series.characters.iter().find(|c| c.id == id).cloned().ok_or_else(|| format!("There is no character {id}"))?;
    if c.outfits.iter().all(|o| o.reference.chosen.is_none()) {
        return Err(format!("Pick a reference picture for {} first", c.name));
    }
    let mut lib = load(dir)?;
    let mut taken: Vec<String> = lib.entries.iter().map(|e| e.id.clone()).collect();
    let entry = id_for(&c.name, &mut taken);
    for o in &mut c.outfits {
        o.reference = copy_chosen(&o.reference, &series_dir, dir, Path::new(&entry))?;
    }
    // relationships name characters of the series it came from
    c.relationships.clear();
    lib.entries.push(Entry { id: entry.clone(), name: c.name.clone(), character: Some(c), location: None });
    save(dir, &lib)?;
    Ok(entry)
}

/// Keeps a location of the open series, with its chosen plate; its entry id.
///
/// # Errors
/// No such location, no chosen plate, or the library could not be written.
pub fn save_location(s: &mut Session, dir: &Path, id: &str) -> std::result::Result<String, String> {
    let (series_dir, series) = open_series(s)?;
    let mut l = series.locations.iter().find(|l| l.id == id).cloned().ok_or_else(|| format!("There is no location {id}"))?;
    if l.plate.chosen.is_none() {
        return Err(format!("Pick a plate for {} first", l.name));
    }
    let mut lib = load(dir)?;
    let mut taken: Vec<String> = lib.entries.iter().map(|e| e.id.clone()).collect();
    let entry = id_for(&l.name, &mut taken);
    l.plate = copy_chosen(&l.plate, &series_dir, dir, Path::new(&entry))?;
    lib.entries.push(Entry { id: entry.clone(), name: l.name.clone(), character: None, location: Some(l) });
    save(dir, &lib)?;
    Ok(entry)
}

/// Copies a library entry into the open series under an id of its own there; that id.
///
/// # Errors
/// No series open, no such entry, or its pictures could not be copied.
pub fn use_entry(s: &mut Session, dir: &Path, entry: &str) -> std::result::Result<String, String> {
    let lib = load(dir)?;
    let e = lib.entries.iter().find(|e| e.id == entry).ok_or_else(|| format!("There is no library entry {entry}"))?;
    let (series_dir, series) = open_series(s)?;
    let new_id = if let Some(c) = &e.character {
        let mut taken: Vec<String> = series.characters.iter().map(|c| c.id.clone()).collect();
        let mut c = c.clone();
        c.id = id_for(&c.name, &mut taken);
        let sub = Path::new("characters").join(&c.id);
        for o in &mut c.outfits {
            o.reference = copy_chosen(&o.reference, dir, &series_dir, &sub)?;
        }
        let id = c.id.clone();
        series.characters.push(c);
        id
    } else if let Some(l) = &e.location {
        let mut taken: Vec<String> = series.locations.iter().map(|l| l.id.clone()).collect();
        let mut l = l.clone();
        l.id = id_for(&l.name, &mut taken);
        l.plate = copy_chosen(&l.plate, dir, &series_dir, Path::new("locations"))?;
        let id = l.id.clone();
        series.locations.push(l);
        id
    } else {
        return Err(format!("The library entry {entry} is empty"));
    };
    mark_changed(series, Stage::Cast);
    save_open(s)?;
    Ok(new_id)
}
