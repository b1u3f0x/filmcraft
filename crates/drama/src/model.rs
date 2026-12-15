//! A drama series as it is saved in `series.json`: plain data the person can read and edit
//! elsewhere. Paths to media are relative to the series' `.drama` folder.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// The `series.json` format this build writes.
pub const VERSION: u32 = 1;

/// One drama series: the story, its people and places, its episodes and where each stage stands.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Series {
    pub version: u32,
    pub title: String,
    pub logline: String,
    /// Look, era and genre notes every picture prompt carries.
    pub style: String,
    /// Only `en` for now: the local voices speak US English.
    pub language: String,
    /// `9:16`, `16:9` or `1:1`.
    pub format: String,
    /// Target length of one episode, 30 to 180 seconds.
    pub target_seconds: u32,
    /// Every episode but the last ends on a hook.
    pub cliffhanger: bool,
    pub source: Source,
    pub episodes: Vec<Episode>,
    pub characters: Vec<Character>,
    pub locations: Vec<Location>,
    pub props: Vec<Prop>,
    pub stages: Vec<StageState>,
    pub cap: Cap,
    /// Shot lists favour framings where a speaking mouth is not the focus (no lip sync yet).
    pub lip_sync_friendly: bool,
}

impl Default for Series {
    fn default() -> Self {
        Self::new("")
    }
}

impl Series {
    /// A new series with the spec's defaults: 9:16, 90 s episodes with cliffhangers, English, a
    /// cap of 40 pictures and 120 s of video, every stage not started.
    pub fn new(title: &str) -> Self {
        Self {
            version: VERSION,
            title: title.to_owned(),
            logline: String::new(),
            style: String::new(),
            language: "en".to_owned(),
            format: "9:16".to_owned(),
            target_seconds: 90,
            cliffhanger: true,
            source: Source::default(),
            episodes: Vec::new(),
            characters: Vec::new(),
            locations: Vec::new(),
            props: Vec::new(),
            stages: Stage::ALL.iter().map(|&stage| StageState { stage, status: Status::NotStarted, message: String::new() }).collect(),
            cap: Cap::default(),
            lip_sync_friendly: true,
        }
    }

    /// Where `stage` stands (a series from an older build may lack later stages: not started).
    pub fn stage(&self, stage: Stage) -> Status {
        self.stages.iter().find(|s| s.stage == stage).map_or(Status::NotStarted, |s| s.status)
    }

    /// Sets where `stage` stands and the message shown beside it.
    pub fn set_stage(&mut self, stage: Stage, status: Status, message: impl Into<String>) {
        let message = message.into();
        match self.stages.iter_mut().find(|s| s.stage == stage) {
            Some(s) => {
                s.status = status;
                s.message = message;
            }
            None => self.stages.push(StageState { stage, status, message }),
        }
    }
}

/// What the series started from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Source {
    /// A one-line idea the Story stage turns into an outline.
    pub idea: String,
    /// A pasted script or story, used as the outline as it is.
    pub script: String,
    /// The story outline the Episodes stage splits.
    pub outline: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Character {
    /// A file-safe id, unique in the series.
    pub id: String,
    pub name: String,
    pub aliases: Vec<String>,
    pub intro: String,
    pub relationships: Vec<Relation>,
    /// Face, hair, build and age: never changes.
    pub fixed_look: String,
    pub outfits: Vec<Outfit>,
    pub voice: Voice,
}

/// Who the character is to another, and what they call them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Relation {
    /// The other character's id.
    pub to: String,
    pub calls: String,
}

/// A named look, with why the character wears it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Outfit {
    pub name: String,
    pub look: String,
    pub reason: String,
    pub reference: Pick,
}

/// A FilmCraft narration voice and how it speaks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Voice {
    pub voice: String,
    /// `extraLow`, `low`, `default`, `high` or `extraHigh`.
    pub pitch: String,
    /// 0.5 to 2.
    pub pace: f32,
}

impl Default for Voice {
    fn default() -> Self {
        Self { voice: String::new(), pitch: "default".to_owned(), pace: 1.0 }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Location {
    pub id: String,
    pub name: String,
    pub description: String,
    pub plate: Pick,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prop {
    pub id: String,
    pub name: String,
    pub description: String,
}

/// Candidate pictures, the one chosen, and earlier choices for undo.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pick {
    /// Relative to the `.drama` folder.
    pub candidates: Vec<PathBuf>,
    pub chosen: Option<usize>,
    pub history: Vec<Option<usize>>,
}

impl Pick {
    /// The chosen picture, if any and if it is still a candidate.
    pub fn chosen_path(&self) -> Option<&PathBuf> {
        self.chosen.and_then(|i| self.candidates.get(i))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Episode {
    pub number: u32,
    pub title: String,
    pub summary: String,
    /// What makes the viewer watch the next episode.
    pub hook: String,
    /// This episode's part of the story.
    pub text: String,
    pub scenes: Vec<Scene>,
    /// Animatic sequences built for this episode, oldest first (project item ids).
    pub sequences: Vec<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scene {
    pub number: u32,
    pub title: String,
    /// A location id.
    pub location: String,
    pub shots: Vec<Shot>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shot {
    pub number: u32,
    pub shot_type: String,
    pub camera: String,
    /// A location id.
    pub location: String,
    pub cast: Vec<ShotCast>,
    pub action: String,
    /// Composition, lighting and palette.
    pub look_notes: String,
    pub lines: Vec<Line>,
    pub seconds: f32,
    /// This shot's last frame starts the next shot.
    pub continues: bool,
}

/// A character in a shot, in one of their outfits, with acting notes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShotCast {
    pub character: String,
    pub outfit: String,
    pub acting: String,
}

/// One line of dialogue.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Line {
    /// A character id.
    pub speaker: String,
    pub text: String,
    /// Kept for captions, acting notes and a later voice service; the local voices don't speak it.
    pub emotion: String,
    /// Relative to the `.drama` folder.
    pub voice_file: Option<PathBuf>,
    pub voice_seconds: Option<f32>,
}

/// A stage of the pipeline, in order. Phase 3 adds Keyframes, Clips and Finish.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Story,
    Episodes,
    Cast,
    References,
    #[serde(rename = "shotlist")]
    ShotList,
    Voices,
    Animatic,
}

impl Stage {
    pub const ALL: [Stage; 7] = [Stage::Story, Stage::Episodes, Stage::Cast, Stage::References, Stage::ShotList, Stage::Voices, Stage::Animatic];

    /// The stage that must be approved before this one runs.
    pub fn previous(self) -> Option<Stage> {
        let i = Stage::ALL.iter().position(|&s| s == self)?;
        i.checked_sub(1).map(|p| Stage::ALL[p])
    }

    /// The name shown and used in commands: `story`, `episodes`, …
    pub fn name(self) -> &'static str {
        match self {
            Stage::Story => "story",
            Stage::Episodes => "episodes",
            Stage::Cast => "cast",
            Stage::References => "references",
            Stage::ShotList => "shotlist",
            Stage::Voices => "voices",
            Stage::Animatic => "animatic",
        }
    }

    /// The label the panel shows: `Story`, `Shot list`, …
    pub fn label(self) -> &'static str {
        match self {
            Stage::Story => "Story",
            Stage::Episodes => "Episodes",
            Stage::Cast => "Cast",
            Stage::References => "References",
            Stage::ShotList => "Shot list",
            Stage::Voices => "Voices",
            Stage::Animatic => "Animatic",
        }
    }

    /// The stage named `name` (as [`Stage::name`] gives it, any case).
    pub fn parse(name: &str) -> Option<Stage> {
        Stage::ALL.into_iter().find(|s| s.name().eq_ignore_ascii_case(name.trim()))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    #[default]
    NotStarted,
    Running,
    /// Done and waiting for the person's approval.
    Ready,
    Approved,
    /// An earlier stage changed since this one ran; its results are kept until it runs again.
    Stale,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageState {
    pub stage: Stage,
    #[serde(default)]
    pub status: Status,
    #[serde(default)]
    pub message: String,
}

/// The per-run limit on paid work, and what this series has used of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cap {
    pub images: u32,
    pub video_seconds: u32,
    pub used_images: u32,
    pub used_video_seconds: u32,
}

impl Default for Cap {
    fn default() -> Self {
        Self { images: 40, video_seconds: 120, used_images: 0, used_video_seconds: 0 }
    }
}

impl Cap {
    /// Pictures still allowed.
    pub fn images_left(&self) -> u32 {
        self.images.saturating_sub(self.used_images)
    }
}
