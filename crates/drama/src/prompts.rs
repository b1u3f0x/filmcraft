//! The prompt templates (`crates/drama/prompts/*.txt`, written for FilmCraft) and reading the
//! model's replies.
//!
//! A template's `{{name}}` is replaced by the value given for `name`; a `{{#name}}…{{/name}}`
//! section is kept when that value is non-empty and not `no`, and dropped otherwise. Every value a
//! template uses must be given.
//!
//! Replies are asked for as JSON in the prompt text (not through a structured-output setting, so
//! local models without it work). [`parse`] takes the JSON from a reply that wraps it in prose or a
//! code fence.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// The templates, in pipeline order.
pub const NAMES: [&str; 6] = ["story", "episodes", "cast", "shots", "camera", "acting"];

fn template(name: &str) -> Option<&'static str> {
    Some(match name {
        "story" => include_str!("../prompts/story.txt"),
        "episodes" => include_str!("../prompts/episodes.txt"),
        "cast" => include_str!("../prompts/cast.txt"),
        "shots" => include_str!("../prompts/shots.txt"),
        "camera" => include_str!("../prompts/camera.txt"),
        "acting" => include_str!("../prompts/acting.txt"),
        _ => return None,
    })
}

/// The template `name` with `vars` filled in.
///
/// # Errors
/// An unknown template, or values the template needs that were not given (named).
pub fn render(name: &str, vars: &[(&str, &str)]) -> Result<String, String> {
    let mut text = template(name).ok_or_else(|| format!("there is no prompt template called {name}"))?.to_owned();
    let value = |key: &str| vars.iter().rev().find(|(k, _)| *k == key).map(|(_, v)| *v);
    // sections first: {{#key}}…{{/key}}
    while let Some(open) = text.find("{{#") {
        let Some(close) = text[open..].find("}}").map(|i| open + i) else { break };
        let key = text[open + 3..close].to_owned();
        let end_tag = format!("{{{{/{key}}}}}");
        let Some(end) = text[close..].find(&end_tag).map(|i| close + i) else {
            return Err(format!("the {name} template does not close the section {key}"));
        };
        let keep = match value(&key) {
            Some(v) => !v.trim().is_empty() && !v.trim().eq_ignore_ascii_case("no"),
            None => return Err(format!("the {name} prompt needs a value for {key}")),
        };
        let inner = if keep { text[close + 2..end].to_owned() } else { String::new() };
        text.replace_range(open..end + end_tag.len(), &inner);
    }
    let mut out = String::with_capacity(text.len());
    let mut missing = Vec::new();
    let mut rest = text.as_str();
    while let Some(open) = rest.find("{{") {
        out.push_str(&rest[..open]);
        let Some(close) = rest[open..].find("}}").map(|i| open + i) else {
            out.push_str(&rest[open..]);
            rest = "";
            break;
        };
        let key = &rest[open + 2..close];
        match value(key) {
            Some(v) => out.push_str(v),
            None => {
                if !missing.contains(&key) {
                    missing.push(key);
                }
            }
        }
        rest = &rest[close + 2..];
    }
    out.push_str(rest);
    if !missing.is_empty() {
        return Err(format!("the {name} prompt needs values for {}", missing.join(", ")));
    }
    Ok(out)
}

/// The JSON in a model's reply, read as `T`.
///
/// # Errors
/// What was wrong, with the first 2000 characters of the reply.
pub fn parse<T: DeserializeOwned>(reply: &str) -> Result<T, String> {
    let mut last = String::from("no JSON found");
    for candidate in candidates(reply) {
        match serde_json::from_str::<T>(candidate) {
            Ok(v) => return Ok(v),
            Err(e) => last = e.to_string(),
        }
    }
    let shown: String = reply.chars().take(2000).collect();
    Err(format!("The model's answer was not the JSON asked for ({last}). It said:\n{shown}"))
}

/// Where the JSON may be: the whole reply, a fenced block, or the outermost `{…}` / `[…]` span.
fn candidates(reply: &str) -> Vec<&str> {
    let mut out = vec![reply.trim()];
    if let Some(start) = reply.find("```") {
        let body = &reply[start + 3..];
        let body = body.strip_prefix("json").or_else(|| body.strip_prefix("JSON")).unwrap_or(body);
        if let Some(end) = body.find("```") {
            out.push(body[..end].trim());
        }
    }
    for (open, close) in [('{', '}'), ('[', ']')] {
        if let (Some(a), Some(b)) = (reply.find(open), reply.rfind(close))
            && a < b
        {
            out.push(&reply[a..=b]);
        }
    }
    out
}

// ---- reply shapes ------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoryReply {
    pub title: String,
    pub logline: String,
    pub style: String,
    pub outline: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpisodesReply {
    pub episodes: Vec<EpisodeReply>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EpisodeReply {
    pub title: String,
    pub summary: String,
    pub hook: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CastReply {
    pub characters: Vec<CharacterReply>,
    #[serde(default)]
    pub locations: Vec<NamedReply>,
    #[serde(default)]
    pub props: Vec<NamedReply>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CharacterReply {
    pub name: String,
    pub aliases: Vec<String>,
    pub intro: String,
    pub relationships: Vec<RelationReply>,
    pub fixed_look: String,
    pub outfits: Vec<OutfitReply>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RelationReply {
    /// The other character's name.
    pub to: String,
    pub calls: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OutfitReply {
    pub name: String,
    pub look: String,
    pub reason: String,
}

/// A location or a prop.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NamedReply {
    pub name: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShotsReply {
    pub scenes: Vec<SceneReply>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SceneReply {
    pub number: u32,
    pub title: String,
    pub location: String,
    pub shots: Vec<ShotReply>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShotReply {
    /// Numbered through the whole episode.
    pub number: u32,
    pub location: String,
    pub cast: Vec<CastInShot>,
    pub action: String,
    pub lines: Vec<LineReply>,
    pub seconds: Option<f32>,
    pub continues: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CastInShot {
    pub character: String,
    pub outfit: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LineReply {
    pub speaker: String,
    pub text: String,
    pub emotion: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CameraReply {
    pub shots: Vec<CameraShot>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CameraShot {
    pub number: u32,
    #[serde(default)]
    pub shot_type: String,
    #[serde(default)]
    pub camera: String,
    #[serde(default)]
    pub look_notes: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActingReply {
    pub shots: Vec<ActingShot>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActingShot {
    pub number: u32,
    #[serde(default)]
    pub acting: Vec<ActingNote>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ActingNote {
    pub character: String,
    pub notes: String,
}
