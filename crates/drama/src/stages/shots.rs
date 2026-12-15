//! Stage 5, Shot list: for one episode, three Write passes in order: `shots` (scenes and shots,
//! checked against the cast and locations), `camera` and `acting`, each merged by shot number.

use std::collections::HashSet;

use filmcraft_engine::Result;
use filmcraft_engine::Session;
use filmcraft_engine::commands::CommandSpec;
use serde_json::{Value, json};

use super::{REPLY_PROBLEM, Runner, answer, begin, with_series};
use crate::commands::{bad, fail, unjournaled};
use crate::model::{Episode, Line, Scene, Series, Shot, ShotCast, Stage, Status};
use crate::prompts::{self, ActingReply, CameraReply, ShotsReply};
use crate::state::{PendingStage, can_run, mark_changed, open_series};

/// A shot's length when the model gives none, or one outside [`MIN_SECONDS`]–[`MAX_SECONDS`].
pub const DEFAULT_SECONDS: f32 = 3.0;
pub const MIN_SECONDS: f32 = 1.0;
pub const MAX_SECONDS: f32 = 15.0;

pub fn commands() -> Vec<CommandSpec> {
    vec![unjournaled("drama.shotList", "Make Drama Shot List", r#"{"episode":int,"wait":bool=false}"#, shot_list_cmd)]
}

fn shot_list_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let episode = p["episode"].as_u64().ok_or_else(|| bad("drama.shotList", "need `episode`"))? as u32;
    let job = run(s, episode, &Runner::agent()).map_err(fail)?;
    Ok(answer(s, Stage::ShotList, Some(job), p["wait"].as_bool().unwrap_or(false)))
}

/// `id: name (outfits: a, b)` for every character.
fn characters_text(series: &Series) -> String {
    series
        .characters
        .iter()
        .map(|c| format!("{}: {} (outfits: {})", c.id, c.name, c.outfits.iter().map(|o| o.name.as_str()).collect::<Vec<_>>().join(", ")))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Starts the shots pass for `episode`.
///
/// # Errors
/// No series open, References not approved, no such episode, or the job could not start.
pub fn run(s: &mut Session, episode: u32, runner: &Runner) -> std::result::Result<u64, String> {
    let (_, series) = open_series(s)?;
    can_run(series, Stage::ShotList)?;
    let ep = series.episodes.iter().find(|e| e.number == episode).ok_or_else(|| format!("There is no episode {episode}"))?;
    let locations = series.locations.iter().map(|l| format!("{}: {}", l.id, l.name)).collect::<Vec<_>>().join("; ");
    let prompt = prompts::render(
        "shots",
        &[
            ("target_seconds", &series.target_seconds.to_string()),
            ("episode", &format!("{}\n\n{}", ep.title, ep.text)),
            ("characters", &characters_text(series)),
            ("locations", &locations),
            ("lip_sync_friendly", if series.lip_sync_friendly { "yes" } else { "no" }),
        ],
    )?;
    begin(s, Stage::ShotList, prompt, Some(episode), 0, runner)
}

/// The episode's shots as the later passes see them.
fn shots_json(ep: &Episode) -> String {
    let shots: Vec<Value> = ep
        .scenes
        .iter()
        .flat_map(|sc| &sc.shots)
        .map(|sh| {
            json!({
                "number": sh.number,
                "shot_type": sh.shot_type,
                "camera": sh.camera,
                "location": sh.location,
                "cast": sh.cast.iter().map(|c| json!({"character": c.character, "outfit": c.outfit})).collect::<Vec<_>>(),
                "action": sh.action,
                "lines": sh.lines.iter().map(|l| json!({"speaker": l.speaker, "text": l.text, "emotion": l.emotion})).collect::<Vec<_>>(),
            })
        })
        .collect();
    serde_json::to_string_pretty(&shots).unwrap_or_default()
}

fn episode_mut(series: &mut Series, n: Option<u32>) -> std::result::Result<&mut Episode, String> {
    let n = n.ok_or("the shot list job names no episode")?;
    series.episodes.iter_mut().find(|e| e.number == n).ok_or_else(|| format!("episode {n} was removed"))
}

/// The scenes in a shots reply, checked against the series' cast and locations.
fn scenes_from(series: &Series, reply: ShotsReply) -> std::result::Result<Vec<Scene>, String> {
    let problem = |what: String| format!("{REPLY_PROBLEM}{what}");
    let has_location = |id: &str| series.locations.iter().any(|l| l.id == id);
    let mut numbers = HashSet::new();
    let mut scenes = Vec::new();
    for sc in reply.scenes {
        if !sc.location.is_empty() && !has_location(&sc.location) {
            return Err(problem(format!("scene {} is at an unknown location {}", sc.number, sc.location)));
        }
        let mut shots = Vec::new();
        for sh in sc.shots {
            if !numbers.insert(sh.number) {
                return Err(problem(format!("shot number {} is used twice", sh.number)));
            }
            let location = if sh.location.trim().is_empty() { sc.location.clone() } else { sh.location.clone() };
            if !location.is_empty() && !has_location(&location) {
                return Err(problem(format!("shot {} is at an unknown location {location}", sh.number)));
            }
            let mut cast = Vec::new();
            for c in sh.cast {
                let ch = series
                    .characters
                    .iter()
                    .find(|x| x.id == c.character)
                    .ok_or_else(|| problem(format!("shot {} has an unknown character {}", sh.number, c.character)))?;
                let outfit = if c.outfit.trim().is_empty() {
                    ch.outfits.first().map(|o| o.name.clone()).unwrap_or_default()
                } else if ch.outfits.iter().any(|o| o.name == c.outfit) {
                    c.outfit
                } else {
                    return Err(problem(format!("shot {}: {} has no outfit {}", sh.number, ch.id, c.outfit)));
                };
                cast.push(ShotCast { character: c.character, outfit, acting: String::new() });
            }
            let mut lines = Vec::new();
            for l in sh.lines {
                if !series.characters.iter().any(|x| x.id == l.speaker) {
                    return Err(problem(format!("shot {} has a line by an unknown character {}", sh.number, l.speaker)));
                }
                lines.push(Line { speaker: l.speaker, text: l.text, emotion: l.emotion, ..Line::default() });
            }
            let seconds = sh.seconds.filter(|x| (MIN_SECONDS..=MAX_SECONDS).contains(x)).unwrap_or(DEFAULT_SECONDS);
            shots.push(Shot { number: sh.number, location, cast, action: sh.action, lines, seconds, continues: sh.continues, ..Shot::default() });
        }
        scenes.push(Scene { number: sc.number, title: sc.title, location: sc.location, shots });
    }
    if numbers.is_empty() {
        return Err(problem("there are no shots".into()));
    }
    Ok(scenes)
}

fn shot_mut(ep: &mut Episode, number: u32) -> std::result::Result<&mut Shot, String> {
    ep.scenes.iter_mut().flat_map(|sc| &mut sc.shots).find(|sh| sh.number == number).ok_or_else(|| format!("{REPLY_PROBLEM}there is no shot {number}"))
}

/// Applies one pass's reply; the next pass's prompt, or `None` after the last.
pub(super) fn apply(s: &mut Session, p: &PendingStage, text: &str) -> std::result::Result<Option<String>, String> {
    match p.pass {
        0 => {
            let reply: ShotsReply = prompts::parse(text)?;
            with_series(s, &p.folder, |series| {
                let scenes = scenes_from(series, reply)?;
                let style = series.style.clone();
                let ep = episode_mut(series, p.episode)?;
                ep.scenes = scenes;
                let shots = shots_json(ep);
                mark_changed(series, Stage::ShotList);
                series.set_stage(Stage::ShotList, Status::Running, "Choosing the camera…");
                prompts::render("camera", &[("style", &style), ("shots", &shots)]).map(Some)
            })
        }
        1 => {
            let reply: CameraReply = prompts::parse(text)?;
            with_series(s, &p.folder, |series| {
                let characters = characters_text(series);
                let ep = episode_mut(series, p.episode)?;
                for c in reply.shots {
                    let sh = shot_mut(ep, c.number)?;
                    sh.shot_type = c.shot_type;
                    sh.camera = c.camera;
                    sh.look_notes = c.look_notes;
                }
                let shots = shots_json(ep);
                series.set_stage(Stage::ShotList, Status::Running, "Directing the acting…");
                prompts::render("acting", &[("characters", &characters), ("shots", &shots)]).map(Some)
            })
        }
        _ => {
            let reply: ActingReply = prompts::parse(text)?;
            with_series(s, &p.folder, |series| {
                let ep = episode_mut(series, p.episode)?;
                for a in reply.shots {
                    let sh = shot_mut(ep, a.number)?;
                    for note in a.acting {
                        let number = sh.number;
                        let c = sh
                            .cast
                            .iter_mut()
                            .find(|c| c.character == note.character)
                            .ok_or_else(|| format!("{REPLY_PROBLEM}{} is not in shot {number}", note.character))?;
                        c.acting = note.notes;
                    }
                }
                let missing = series.episodes.iter().filter(|e| e.scenes.is_empty()).count();
                let message = if missing == 0 { String::new() } else { format!("{missing} episodes have no shots yet") };
                series.set_stage(Stage::ShotList, Status::Ready, message);
                Ok(None)
            })
        }
    }
}
