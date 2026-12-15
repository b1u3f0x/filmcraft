//! Stage 4, References: candidate pictures for every outfit (fixed look + outfit + series style,
//! full body on a plain background) and every location plate, saved in the series folder and
//! imported into the series' bin. The series' picture cap and, for agents, the agent budget are
//! checked for the whole run before anything is sent.

use std::path::{Path, PathBuf};

use filmcraft_ai::generate::{self, GenerateRequest};
use filmcraft_ai::{Budget, Caller, Kind, budget_path, today};
use filmcraft_engine::Result;
use filmcraft_engine::Session;
use filmcraft_engine::commands::CommandSpec;
use filmcraft_engine::project::BinEntry;
use serde_json::{Value, json};

use super::{Runner, answer, with_series};
use crate::commands::{bad, fail, unjournaled};
use crate::model::{Pick, Series, Stage, Status};
use crate::state::{PendingRef, RefTarget, can_run, mark_changed, open_series, save_open, state};

/// The most candidates one run makes per outfit or plate.
pub const MAX_CANDIDATES: u32 = 4;

pub fn commands() -> Vec<CommandSpec> {
    vec![
        unjournaled(
            "drama.references",
            "Make Drama Reference Pictures",
            r#"{"what":"all|character|location"="all","id":str?,"candidates":int=2,"wait":bool=false}"#,
            references_cmd,
        ),
        unjournaled("drama.pick", "Pick Drama Reference", r#"{"character":str?,"outfit":str?,"location":str?,"candidate":int|null}"#, pick_cmd),
        unjournaled("drama.undoPick", "Undo Drama Pick", r#"{"character":str?,"outfit":str?,"location":str?}"#, undo_pick_cmd),
    ]
}

/// Which references a run makes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    All,
    Character(String),
    Location(String),
}

fn references_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let id = || p["id"].as_str().map(str::to_owned).ok_or_else(|| bad("drama.references", "need `id`"));
    let what = match p["what"].as_str().unwrap_or("all") {
        "all" => What::All,
        "character" => What::Character(id()?),
        "location" => What::Location(id()?),
        other => return Err(bad("drama.references", &format!("unknown `what` {other}"))),
    };
    let n = p["candidates"].as_u64().map_or(2, |n| n.clamp(1, u64::from(MAX_CANDIDATES)) as u32);
    let jobs = run(s, &what, n, &Runner::agent()).map_err(fail)?;
    Ok(answer(s, Stage::References, jobs.first().copied(), p["wait"].as_bool().unwrap_or(false)))
}

/// The pictures one run makes: what each is for, its prompt, aspect and folder (relative to the
/// series folder).
fn targets(series: &Series, what: &What) -> std::result::Result<Vec<(RefTarget, String, String, PathBuf)>, String> {
    let mut out = Vec::new();
    let style = if series.style.trim().is_empty() { String::new() } else { format!(" Style: {}.", series.style.trim()) };
    for c in &series.characters {
        if !matches!(what, What::All) && *what != What::Character(c.id.clone()) {
            continue;
        }
        for o in &c.outfits {
            let prompt = format!(
                "Character reference picture of {}: {}. Wearing: {}.{style} Full body, standing, facing the camera, plain light grey background, even light, no text.",
                c.name,
                c.fixed_look.trim(),
                if o.look.trim().is_empty() { o.name.trim() } else { o.look.trim() },
            );
            let target = RefTarget::Outfit { character: c.id.clone(), outfit: o.name.clone() };
            out.push((target, prompt, "9:16".to_owned(), Path::new("characters").join(&c.id)));
        }
    }
    for l in &series.locations {
        if !matches!(what, What::All) && *what != What::Location(l.id.clone()) {
            continue;
        }
        let prompt = format!("Background plate of {}: {}.{style} Empty of people, no text.", l.name, l.description.trim());
        out.push((RefTarget::Plate { location: l.id.clone() }, prompt, series.format.clone(), PathBuf::from("locations")));
    }
    if out.is_empty() {
        return Err(match what {
            What::All => "There is no cast to picture: run Cast first".into(),
            What::Character(id) => format!("There is no character {id}"),
            What::Location(id) => format!("There is no location {id}"),
        });
    }
    Ok(out)
}

/// The series' bin, `Drama: <title>`, under the root; made when missing.
fn series_bin(s: &mut Session, title: &str) -> std::result::Result<u64, String> {
    let name = format!("Drama: {title}");
    let found = s.project.root.children.iter().find_map(|c| match c {
        BinEntry::Bin(b) if b.name == name => Some(b.id.0),
        _ => None,
    });
    if let Some(b) = found {
        return Ok(b);
    }
    let v = s.execute("file.newBin", json!({ "name": name })).map_err(|e| e.to_string())?;
    v["bin"].as_u64().ok_or_else(|| "Could not make the series' bin.".to_owned())
}

/// Starts a References run: `n` candidates per target. Nothing is sent when the run would pass
/// the series' cap or, for an agent, the agent budget.
///
/// # Errors
/// No series open, Cast not approved, nothing to picture, over the cap or budget, or the first job
/// could not start.
pub fn run(s: &mut Session, what: &What, n: u32, runner: &Runner) -> std::result::Result<Vec<u64>, String> {
    let (folder, series) = open_series(s)?;
    can_run(series, Stage::References)?;
    let targets = targets(series, what)?;
    let total = targets.len() as u32 * n;
    if series.cap.used_images + total > series.cap.images {
        return Err(format!("This run would make {total} pictures; {} left in this series' cap", series.cap.images_left()));
    }
    let title = series.title.clone();
    if runner.caller == Caller::Agent {
        let mut b = Budget::load(&budget_path());
        if b.daily_reset && today() > b.last_reset_day {
            b.reset(today());
        }
        let (left, _) = b.left();
        if left < total {
            return Err(format!(
                "This run would make {total} pictures, over the AI budget for agents: {left} pictures left (set it in Settings › AI Integrations)"
            ));
        }
    }
    let bin = series_bin(s, &title)?;
    state(s).ref_errors.retain(|(f, _)| *f != folder);
    let mut jobs = Vec::new();
    let mut first_error = None;
    'outer: for (target, prompt, aspect, sub) in targets {
        for _ in 0..n {
            let req = GenerateRequest {
                kind: Kind::Picture,
                prompt: prompt.clone(),
                start: None,
                end: None,
                aspect: aspect.clone(),
                seconds: None,
                bin: Some(bin),
                regenerate_of: None,
                dir: Some(folder.join(&sub)),
            };
            match generate::start(s, req, runner.caller, runner.ledger.clone()) {
                Ok(job) => {
                    jobs.push(job);
                    state(s).refs.push(PendingRef { job, folder: folder.clone(), target: target.clone() });
                }
                Err(why) => {
                    first_error = Some(why);
                    break 'outer;
                }
            }
        }
    }
    let (_, series) = open_series(s)?;
    series.cap.used_images += jobs.len() as u32;
    if jobs.is_empty() {
        let why = first_error.unwrap_or_else(|| "Nothing was sent".into());
        series.set_stage(Stage::References, Status::Failed, why.clone());
        save_open(s)?;
        return Err(why);
    }
    let message = first_error.map_or_else(|| "Making pictures…".to_owned(), |why| format!("Only {} pictures were sent: {why}", jobs.len()));
    series.set_stage(Stage::References, Status::Running, message);
    save_open(s)?;
    Ok(jobs)
}

/// The pick a target names in `series`.
fn pick_mut<'a>(series: &'a mut Series, target: &RefTarget) -> Option<&'a mut Pick> {
    match target {
        RefTarget::Outfit { character, outfit } => {
            series.characters.iter_mut().find(|c| c.id == *character)?.outfits.iter_mut().find(|o| o.name == *outfit).map(|o| &mut o.reference)
        }
        RefTarget::Plate { location } => series.locations.iter_mut().find(|l| l.id == *location).map(|l| &mut l.plate),
    }
}

/// Settles finished reference jobs: each picture joins its target's candidates (relative to the
/// series folder); when a series' run is over its stage is ready, or failed when nothing came.
pub fn poll(s: &mut Session) {
    if state(s).refs.is_empty() {
        return;
    }
    let mut done_folders = Vec::new();
    for r in std::mem::take(&mut state(s).refs) {
        let Some(result) = generate::finished(s, r.job) else {
            state(s).refs.push(r);
            continue;
        };
        match result {
            Ok(files) => {
                let rel: Vec<PathBuf> = files.into_iter().map(|(p, _)| p.strip_prefix(&r.folder).map(Path::to_path_buf).unwrap_or(p)).collect();
                let target = r.target.clone();
                let saved = with_series(s, &r.folder, |series| {
                    let pick = pick_mut(series, &target).ok_or("its outfit or location was removed")?;
                    pick.candidates.extend(rel);
                    Ok(())
                });
                if let Err(why) = saved {
                    state(s).ref_errors.push((r.folder.clone(), format!("A picture was made but not kept: {why}")));
                }
            }
            Err(why) => state(s).ref_errors.push((r.folder.clone(), why)),
        }
        done_folders.push(r.folder);
    }
    done_folders.dedup();
    for folder in done_folders {
        if state(s).refs.iter().any(|r| r.folder == folder) {
            continue;
        }
        let errors: Vec<String> = state(s).ref_errors.iter().filter(|(f, _)| *f == folder).map(|(_, e)| e.clone()).collect();
        state(s).ref_errors.retain(|(f, _)| *f != folder);
        let r = with_series(s, &folder, |series| {
            let any = series.characters.iter().flat_map(|c| &c.outfits).any(|o| !o.reference.candidates.is_empty())
                || series.locations.iter().any(|l| !l.plate.candidates.is_empty());
            match (errors.first(), any) {
                (None, _) => series.set_stage(Stage::References, Status::Ready, ""),
                (Some(e), true) => series.set_stage(Stage::References, Status::Ready, format!("{} pictures could not be made: {e}", errors.len())),
                (Some(e), false) => series.set_stage(Stage::References, Status::Failed, e.clone()),
            }
            mark_changed(series, Stage::References);
            Ok(())
        });
        if let Err(e) = r {
            log::warn!("Drama: could not finish the References run: {e}");
        }
    }
}

/// The target `{"character","outfit"}` or `{"location"}` names.
fn target_of(cmd: &str, p: &Value) -> Result<RefTarget> {
    match (p["character"].as_str(), p["outfit"].as_str(), p["location"].as_str()) {
        (Some(c), Some(o), None) => Ok(RefTarget::Outfit { character: c.to_owned(), outfit: o.to_owned() }),
        (None, None, Some(l)) => Ok(RefTarget::Plate { location: l.to_owned() }),
        _ => Err(bad(cmd, "name a `character` and its `outfit`, or a `location`")),
    }
}

/// Sets a target's chosen candidate (`None` clears it), keeping the old choice for undo.
///
/// # Errors
/// No series open, no such target, or no such candidate.
pub fn pick(s: &mut Session, target: &RefTarget, candidate: Option<usize>) -> std::result::Result<(), String> {
    let (_, series) = open_series(s)?;
    let p = pick_mut(series, target).ok_or("There is no such outfit or location")?;
    if let Some(i) = candidate
        && i >= p.candidates.len()
    {
        return Err(format!("There is no picture {i}: there are {}", p.candidates.len()));
    }
    let old = p.chosen;
    p.history.push(old);
    p.chosen = candidate;
    mark_changed(series, Stage::References);
    save_open(s)
}

/// Restores a target's previous choice.
///
/// # Errors
/// No series open, no such target, or nothing to undo.
pub fn undo_pick(s: &mut Session, target: &RefTarget) -> std::result::Result<(), String> {
    let (_, series) = open_series(s)?;
    let p = pick_mut(series, target).ok_or("There is no such outfit or location")?;
    let previous = p.history.pop().ok_or("There is no pick to undo")?;
    p.chosen = previous;
    mark_changed(series, Stage::References);
    save_open(s)
}

fn pick_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let target = target_of("drama.pick", p)?;
    let candidate = match &p["candidate"] {
        Value::Null => None,
        v => Some(v.as_u64().ok_or_else(|| bad("drama.pick", "`candidate` is a number or null"))? as usize),
    };
    pick(s, &target, candidate).map_err(fail)?;
    Ok(json!({ "ok": true }))
}

fn undo_pick_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let target = target_of("drama.undoPick", p)?;
    undo_pick(s, &target).map_err(fail)?;
    Ok(json!({ "ok": true }))
}
