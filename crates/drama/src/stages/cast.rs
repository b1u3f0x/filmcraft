//! Stage 3, Cast: characters (a fixed look plus outfits), locations and props, each with a unique,
//! file-safe id; every character gets a voice.

use filmcraft_engine::Result;
use filmcraft_engine::Session;
use filmcraft_engine::commands::CommandSpec;
use serde_json::Value;

use super::{REPLY_PROBLEM, Runner, answer, begin, with_series};
use crate::commands::{fail, unjournaled};
use crate::model::{Character, Location, Outfit, Prop, Relation, Stage, Status, Voice};
use crate::prompts::{self, CastReply};
use crate::state::{PendingStage, can_run, mark_changed, open_series};
use crate::store::safe_name;

/// Voices handed out in turn (built-in, so no download is needed to hear them).
const VOICES: [&str; 2] = ["basic-female", "basic-male"];

pub fn commands() -> Vec<CommandSpec> {
    vec![unjournaled("drama.extractCast", "Extract Drama Cast", r#"{"wait":bool=false}"#, cast_cmd)]
}

fn cast_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let job = run(s, &Runner::agent()).map_err(fail)?;
    Ok(answer(s, Stage::Cast, Some(job), p["wait"].as_bool().unwrap_or(false)))
}

/// Starts Cast.
///
/// # Errors
/// No series open, Episodes not approved, or the job could not start.
pub fn run(s: &mut Session, runner: &Runner) -> std::result::Result<u64, String> {
    let (_, series) = open_series(s)?;
    can_run(series, Stage::Cast)?;
    let story: Vec<String> = series.episodes.iter().map(|e| format!("Episode {}: {}\n{}", e.number, e.title, e.text)).collect();
    let prompt = prompts::render("cast", &[("style", &series.style), ("outline", &story.join("\n\n"))])?;
    begin(s, Stage::Cast, prompt, None, 0, runner)
}

/// `name` as an id: lower case, spaces as `-`, file-unsafe characters as `_`, unique in `taken`.
pub fn id_for(name: &str, taken: &mut Vec<String>) -> String {
    let base = safe_name(&name.trim().to_lowercase()).split_whitespace().collect::<Vec<_>>().join("-");
    let mut id = base.clone();
    let mut n = 2;
    while taken.contains(&id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    taken.push(id.clone());
    id
}

pub(super) fn apply(s: &mut Session, p: &PendingStage, text: &str) -> std::result::Result<(), String> {
    let reply: CastReply = prompts::parse(text)?;
    if reply.characters.is_empty() {
        return Err(format!("{REPLY_PROBLEM}there are no characters"));
    }
    let mut taken = Vec::new();
    let ids: Vec<String> = reply.characters.iter().map(|c| id_for(&c.name, &mut taken)).collect();
    // a relationship names a character; the first with that name wins
    // (or an alias); failing that, the one character whose name starts with that word
    let id_of = |name: &str| {
        let name = name.trim();
        let same = |n: &str| n.trim().eq_ignore_ascii_case(name);
        let first = |n: &str| n.split(|c: char| c.is_whitespace() || c == '/').next().is_some_and(same);
        reply
            .characters
            .iter()
            .position(|c| same(&c.name) || c.aliases.iter().any(|a| same(a)))
            .or_else(|| {
                let hits: Vec<usize> = reply.characters.iter().enumerate().filter(|(_, c)| first(&c.name)).map(|(i, _)| i).collect();
                (hits.len() == 1).then(|| hits[0])
            })
            .map(|i| ids[i].clone())
    };
    let characters: Vec<Character> = reply
        .characters
        .iter()
        .zip(&ids)
        .enumerate()
        .map(|(i, (c, id))| {
            let mut outfits: Vec<Outfit> =
                c.outfits.iter().map(|o| Outfit { name: o.name.clone(), look: o.look.clone(), reason: o.reason.clone(), ..Outfit::default() }).collect();
            if outfits.is_empty() {
                outfits.push(Outfit { name: "default".into(), ..Outfit::default() });
            }
            Character {
                id: id.clone(),
                name: c.name.clone(),
                aliases: c.aliases.clone(),
                intro: c.intro.clone(),
                relationships: c.relationships.iter().map(|r| Relation { to: id_of(&r.to).unwrap_or_else(|| r.to.clone()), calls: r.calls.clone() }).collect(),
                fixed_look: c.fixed_look.clone(),
                outfits,
                voice: Voice { voice: VOICES[i % VOICES.len()].into(), ..Voice::default() },
            }
        })
        .collect();
    let mut taken = Vec::new();
    let locations: Vec<Location> = reply
        .locations
        .iter()
        .map(|l| Location { id: id_for(&l.name, &mut taken), name: l.name.clone(), description: l.description.clone(), ..Location::default() })
        .collect();
    let mut taken = Vec::new();
    let props = reply.props.iter().map(|x| Prop { id: id_for(&x.name, &mut taken), name: x.name.clone(), description: x.description.clone() }).collect();
    with_series(s, &p.folder, |series| {
        // a character, outfit or location found again keeps its chosen voice and its pictures
        let mut characters = characters;
        for c in &mut characters {
            let Some(old) = series.characters.iter().find(|o| o.id == c.id) else { continue };
            c.voice = old.voice.clone();
            for o in &mut c.outfits {
                if let Some(was) = old.outfits.iter().find(|w| w.name == o.name) {
                    o.reference = was.reference.clone();
                }
            }
        }
        let mut locations: Vec<Location> = locations;
        for l in &mut locations {
            if let Some(old) = series.locations.iter().find(|o| o.id == l.id) {
                l.plate = old.plate.clone();
            }
        }
        series.characters = characters;
        series.locations = locations;
        series.props = props;
        series.set_stage(Stage::Cast, Status::Ready, "");
        mark_changed(series, Stage::Cast);
        Ok(())
    })
}
