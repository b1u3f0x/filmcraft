//! Stage 7, Animatic: a new sequence `<Episode title> v<n>` built from the episode's pictures,
//! voices and lines, with existing commands only. An existing sequence is never changed.
//!
//! - V1: one picture per shot for the shot's length: the location's chosen plate, else the first
//!   cast member's chosen reference, else black video.
//! - A1: each line's voice, the first 0.25 s (rounded to 8 frames) into its shot, each next one
//!   after the previous line and a short gap. All times sit on 30 fps frame boundaries.
//! - Captions: one per non-empty line, with its exact text, timed to its voice.
//! - Markers: one per shot, `Shot <scene>.<shot>`, with the action as the comment.
//!
//! Media is imported into the bin **Drama › Episode <n>**.

use std::path::{Path, PathBuf};

use filmcraft_engine::Result;
use filmcraft_engine::Session;
use filmcraft_engine::commands::CommandSpec;
use filmcraft_engine::project::{BinEntry, BinId};
use filmcraft_engine::time::TICKS_PER_SECOND;
use serde_json::{Value, json};

use super::voices::GAP_PER_LINE;
use crate::commands::{bad, fail, unjournaled};
use crate::model::{Series, Shot, Stage, Status};
use crate::state::{can_run, mark_changed, open_series, save_open};

/// Where the first line of a shot starts, from the shot's start.
pub const LINE_LEAD: f64 = 0.25;
/// Frames per second of the animatic.
pub const FPS: f64 = 30.0;
/// Spoken words per second, for a caption whose line has no voice file.
const WORDS_PER_SECOND: f64 = 2.5;

pub fn commands() -> Vec<CommandSpec> {
    vec![unjournaled("drama.animatic", "Build Drama Animatic", r#"{"episode":int}"#, animatic_cmd)]
}

fn animatic_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let episode = p["episode"].as_u64().ok_or_else(|| bad("drama.animatic", "need `episode`"))? as u32;
    let (id, name) = build(s, episode).map_err(fail)?;
    Ok(json!({ "sequence": id, "name": name }))
}

/// One frame of the animatic, in ticks.
const FRAME: i64 = TICKS_PER_SECOND / FPS as i64;

/// `seconds` as whole frames, in ticks: the timeline keeps clips on frame boundaries.
fn ticks(seconds: f64) -> i64 {
    (seconds * FPS).round() as i64 * FRAME
}

/// `t` moved up to the next frame boundary.
fn frame_ceil(t: i64) -> i64 {
    (t + FRAME - 1) / FRAME * FRAME
}

/// The sequence size for a series format.
pub fn frame_size(format: &str) -> (u32, u32) {
    match format {
        "16:9" => (1920, 1080),
        "1:1" => (1080, 1080),
        _ => (1080, 1920),
    }
}

/// The bin `name` under `parent` (the root when `None`); made when missing.
fn bin_named(s: &mut Session, parent: Option<u64>, name: &str) -> std::result::Result<u64, String> {
    let children = match parent {
        Some(p) => s.project.root.find_bin(BinId(p)).map(|b| &b.children),
        None => Some(&s.project.root.children),
    };
    let found = children.into_iter().flatten().find_map(|c| match c {
        BinEntry::Bin(b) if b.name == name => Some(b.id.0),
        _ => None,
    });
    if let Some(b) = found {
        return Ok(b);
    }
    let mut p = json!({ "name": name });
    if let Some(parent) = parent {
        p["parent"] = json!(parent);
    }
    let v = s.execute("file.newBin", p).map_err(|e| e.to_string())?;
    v["bin"].as_u64().ok_or_else(|| format!("Could not make the bin {name}"))
}

/// The project's **Drama** bin, where reference pictures go too.
pub fn drama_bin(s: &mut Session) -> std::result::Result<u64, String> {
    bin_named(s, None, "Drama")
}

/// The picture a shot shows (relative to the series folder), by the fallback order.
fn picture_for(series: &Series, shot: &Shot) -> Option<PathBuf> {
    let plate = series.locations.iter().find(|l| l.id == shot.location).and_then(|l| l.plate.chosen_path());
    let reference = || {
        let c = shot.cast.first()?;
        let ch = series.characters.iter().find(|x| x.id == c.character)?;
        ch.outfits.iter().find(|o| o.name == c.outfit).and_then(|o| o.reference.chosen_path())
    };
    plate.or_else(reference).cloned()
}

fn import(s: &mut Session, path: &Path, bin: u64) -> std::result::Result<u64, String> {
    let v = s.execute("file.import", json!({ "paths": [path.to_string_lossy()], "bin": bin })).map_err(|e| e.to_string())?;
    v["items"][0].as_u64().ok_or_else(|| format!("{} could not be imported: {}", path.display(), v["errors"]))
}

/// Builds the animatic of `episode`: the new sequence's id and name.
///
/// # Errors
/// No series open, Voices not approved, no such episode or no shots, or a command failed (what
/// was made so far stays, and the stage is marked failed).
pub fn build(s: &mut Session, episode: u32) -> std::result::Result<(u64, String), String> {
    let (folder, series) = open_series(s)?;
    can_run(series, Stage::Animatic)?;
    let series = series.clone();
    let ep = series.episodes.iter().find(|e| e.number == episode).ok_or_else(|| format!("There is no episode {episode}"))?;
    if ep.scenes.iter().all(|sc| sc.shots.is_empty()) {
        return Err(format!("Episode {episode} has no shots yet: make its shot list first"));
    }
    // Voices is approved for the series; each episode's lines must have been spoken too, since
    // their lengths set the shots' lengths
    if ep.scenes.iter().flat_map(|sc| &sc.shots).flat_map(|sh| &sh.lines).any(|l| !l.text.trim().is_empty() && l.voice_seconds.is_none()) {
        return Err(format!("Make the voices for episode {episode} first: some lines have none"));
    }
    let name = format!("{} v{}", if ep.title.trim().is_empty() { format!("Episode {episode}") } else { ep.title.trim().to_owned() }, ep.sequences.len() + 1);
    match assemble(s, &series, &folder, episode, &name) {
        Ok(id) => {
            let (_, open) = open_series(s)?;
            if let Some(e) = open.episodes.iter_mut().find(|e| e.number == episode) {
                e.sequences.push(id);
            }
            open.set_stage(Stage::Animatic, Status::Ready, "");
            mark_changed(open, Stage::Animatic);
            save_open(s)?;
            Ok((id, name))
        }
        Err(why) => {
            let (_, open) = open_series(s)?;
            open.set_stage(Stage::Animatic, Status::Failed, why.clone());
            save_open(s)?;
            Err(why)
        }
    }
}

fn assemble(s: &mut Session, series: &Series, folder: &Path, episode: u32, name: &str) -> std::result::Result<u64, String> {
    let ep = series.episodes.iter().find(|e| e.number == episode).ok_or("the episode was removed")?;
    let drama = drama_bin(s)?;
    let bin = bin_named(s, Some(drama), &format!("Episode {episode}"))?;
    let (width, height) = frame_size(&series.format);
    let v = s
        .execute("file.newSequence", json!({ "name": name, "width": width, "height": height, "fps": FPS, "video": 1, "audio": 1, "bin": bin }))
        .map_err(|e| e.to_string())?;
    let seq = v["sequence"].as_u64().ok_or("Could not make the sequence")?;
    s.execute("sequence.open", json!({ "item": seq })).map_err(|e| e.to_string())?;
    let captions =
        s.execute("captions.newTrack", json!({ "format": "Subtitle", "name": "Dialogue", "language": series.language })).map_err(|e| e.to_string())?;
    let caption_track = captions["track"].clone();

    let mut imported: Vec<(PathBuf, u64)> = Vec::new();
    let mut at: i64 = 0;
    for sc in &ep.scenes {
        for sh in &sc.shots {
            let length = ticks(f64::from(sh.seconds));
            let item = match picture_for(series, sh).map(|p| folder.join(p)).filter(|p| p.exists()) {
                Some(path) => match imported.iter().find(|(p, _)| *p == path) {
                    Some((_, id)) => *id,
                    None => {
                        let id = import(s, &path, bin)?;
                        imported.push((path, id));
                        id
                    }
                },
                None => {
                    let v = s.execute("file.newBlackVideo", json!({ "seconds": f64::from(sh.seconds), "bin": bin })).map_err(|e| e.to_string())?;
                    v["item"].as_u64().ok_or("Could not make black video")?
                }
            };
            s.execute("timeline.place", json!({ "item": item, "track": "V1", "time": at, "duration": length, "audio": false }))
                .map_err(|e| format!("Shot {}.{} could not be placed: {e}", sc.number, sh.number))?;
            s.execute("markers.add", json!({ "target": "program", "time": at, "name": format!("Shot {}.{}", sc.number, sh.number), "comment": sh.action }))
                .map_err(|e| e.to_string())?;
            let mut line_at = at + ticks(LINE_LEAD);
            for l in sh.lines.iter().filter(|l| !l.text.trim().is_empty()) {
                let voice = l.voice_file.as_ref().map(|p| folder.join(p)).filter(|p| p.exists());
                let length = match &voice {
                    Some(path) => {
                        let id = import(s, path, bin)?;
                        let v = s.execute("timeline.place", json!({ "item": id, "track": "A1", "time": line_at })).map_err(|e| e.to_string())?;
                        let clip = v["clips"][0].as_u64();
                        s.active_sequence()
                            .and_then(|q| q.audio_tracks.iter().flat_map(|t| &t.items).find(|c| Some(c.id.0) == clip))
                            .map_or_else(|| ticks(f64::from(l.voice_seconds.unwrap_or(1.0))), |c| c.duration.0)
                    }
                    None => ticks((l.text.split_whitespace().count() as f64 / WORDS_PER_SECOND).max(1.0)),
                };
                s.execute(
                    "captions.add",
                    json!({ "track": caption_track, "text": l.text, "time": line_at, "durationSeconds": length as f64 / TICKS_PER_SECOND as f64 }),
                )
                .map_err(|e| e.to_string())?;
                line_at = frame_ceil(line_at + length) + ticks(f64::from(GAP_PER_LINE));
            }
            at += length;
        }
    }
    Ok(seq)
}
