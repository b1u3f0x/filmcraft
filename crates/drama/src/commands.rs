//! The `drama.*` commands. They run as an agent would (`Caller::Agent`): they may run stages and
//! edit the series, spend only within the agent budget and the series' cap, and never approve.

use filmcraft_ai::Caller;
use filmcraft_engine::commands::CommandSpec;
use filmcraft_engine::{EngineError, Result, Session};
use serde_json::{Value, json};

use crate::model::{Series, Stage};
use crate::state::{approve, mark_changed, open_series, save_open, set_open, state};
use crate::store;

/// Every `drama.*` command, for `register_extra`.
pub fn commands() -> Vec<CommandSpec> {
    let mut v = vec![
        unjournaled("drama.new", "New Drama Series", r#"{"title":str,"idea":str?,"script":str?}"#, new_cmd),
        unjournaled("drama.open", "Open Drama Series", "{}", open_cmd),
        unjournaled("drama.inspect", "Inspect Drama Series", r#"{"part":"series|stages|episode"="series","episode":int?}"#, inspect_cmd),
        unjournaled("drama.set", "Edit Drama Series", r#"{"path":"/json/pointer","value":any}"#, set_cmd),
        unjournaled("drama.approve", "Approve Drama Stage", r#"{"stage":"story|episodes|cast|references|shotlist|voices|animatic"}"#, approve_cmd),
    ];
    v.extend(crate::stages::commands());
    v.extend(crate::library::commands());
    v
}

/// A command kept out of the journal: replaying a macro must never spend money again.
pub(crate) fn unjournaled(id: &'static str, label: &'static str, params: &'static str, run: fn(&mut Session, &Value) -> Result<Value>) -> CommandSpec {
    CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: |_| Ok(()), run, journal: false, named: Default::default() }
}

pub(crate) fn fail(e: impl Into<String>) -> EngineError {
    EngineError::Other(e.into())
}

pub(crate) fn bad(cmd: &str, msg: &str) -> EngineError {
    EngineError::BadParams { cmd: cmd.to_owned(), msg: msg.to_owned() }
}

/// `drama.new {"title","idea"?,"script"?}` → `{"folder"}`: a series beside the saved project.
fn new_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let title = p["title"].as_str().map(str::trim).filter(|t| !t.is_empty()).ok_or_else(|| bad("drama.new", "need `title`"))?;
    let project = s.path.clone().ok_or_else(|| fail("Save the project first: a drama series is kept beside the project file"))?;
    let folder = store::folder_for(std::path::Path::new(&project));
    if folder.join("series.json").exists() {
        return Err(fail(format!("{} already has a series: use drama.open", folder.display())));
    }
    let mut series = Series::new(title);
    series.source.idea = p["idea"].as_str().unwrap_or_default().to_owned();
    series.source.script = p["script"].as_str().unwrap_or_default().to_owned();
    store::save(&folder, &series).map_err(fail)?;
    set_open(s, folder.clone(), series);
    Ok(json!({ "folder": folder.to_string_lossy() }))
}

/// `drama.open {}` → `{"folder","title"}`: the series beside the current project.
fn open_cmd(s: &mut Session, _: &Value) -> Result<Value> {
    let project = s.path.clone().ok_or_else(|| fail("Save the project first: a drama series is kept beside the project file"))?;
    let folder = store::folder_for(std::path::Path::new(&project));
    let series = store::load(&folder).map_err(fail)?;
    let title = series.title.clone();
    set_open(s, folder.clone(), series);
    Ok(json!({ "folder": folder.to_string_lossy(), "title": title }))
}

/// `drama.inspect {"part"?,"episode"?}` → the series, `{"stages":[…]}`, or one episode.
fn inspect_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let (_, series) = open_series(s).map_err(fail)?;
    match p["part"].as_str().unwrap_or("series") {
        "series" => serde_json::to_value(&*series).map_err(|e| fail(e.to_string())),
        "stages" => Ok(json!({ "stages": series.stages })),
        "episode" => {
            let n = p["episode"].as_u64().ok_or_else(|| bad("drama.inspect", "need `episode`"))?;
            let ep = series.episodes.iter().find(|e| u64::from(e.number) == n).ok_or_else(|| fail(format!("no episode {n}")))?;
            serde_json::to_value(ep).map_err(|e| fail(e.to_string()))
        }
        other => Err(bad("drama.inspect", &format!("unknown part {other}"))),
    }
}

/// The stage whose result the JSON pointer `path` edits: later stages go stale.
pub(crate) fn owner_of(path: &str) -> Option<Stage> {
    let parts: Vec<&str> = path.split('/').skip(1).collect();
    match parts.as_slice() {
        ["title" | "logline" | "style" | "source", ..] => Some(Stage::Story),
        ["episodes", _, "scenes", ..] => Some(Stage::ShotList),
        ["episodes", _, "sequences", ..] => None,
        ["episodes", ..] => Some(Stage::Episodes),
        ["characters", _, "outfits", _, "reference", ..] | ["locations", _, "plate", ..] => Some(Stage::References),
        ["characters" | "locations" | "props", ..] => Some(Stage::Cast),
        _ => None,
    }
}

/// `drama.set {"path":"/json/pointer","value"}` → `{"ok":true}`: edits one field of the series.
fn set_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let path = p["path"].as_str().ok_or_else(|| bad("drama.set", "need `path` (a JSON pointer such as /episodes/0/title)"))?;
    if !path.starts_with('/') || path == "/" {
        return Err(bad("drama.set", "`path` must be a JSON pointer such as /episodes/0/title"));
    }
    if path == "/version" || path == "/stages" || path.starts_with("/stages/") {
        return Err(fail("The version and stage states are FilmCraft's to change"));
    }
    if path == "/cap" || path.starts_with("/cap/") {
        return Err(fail("The series' cap is yours to change, in Drama Studio's References view"));
    }
    let value = p.get("value").cloned().ok_or_else(|| bad("drama.set", "need `value`"))?;
    let (_, series) = open_series(s).map_err(fail)?;
    let mut doc = serde_json::to_value(&*series).map_err(|e| fail(e.to_string()))?;
    let slot = doc.pointer_mut(path).ok_or_else(|| fail(format!("{path} is not a field of the series")))?;
    *slot = value;
    let mut edited: Series = serde_json::from_value(doc).map_err(|e| fail(format!("{path}: {e}")))?;
    if edited.language != "en" {
        return Err(fail("Only English voices for now: the series language stays en"));
    }
    if let Some(stage) = owner_of(path) {
        mark_changed(&mut edited, stage);
    }
    *series = edited;
    save_open(s).map_err(fail)?;
    Ok(json!({ "ok": true }))
}

/// `drama.approve {"stage"}`: always refused here: approving is the person's, in the window.
fn approve_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let stage = p["stage"].as_str().and_then(Stage::parse).ok_or_else(|| bad("drama.approve", "need `stage` (story, episodes, cast, …)"))?;
    approve(s, stage, Caller::Agent).map_err(fail)?;
    Ok(json!({ "ok": true }))
}

/// The open series' current stage states, for the UI and tests.
pub fn stages(s: &mut Session) -> Vec<(Stage, crate::model::Status)> {
    state(s).series.as_ref().map(|x| x.stages.iter().map(|st| (st.stage, st.status)).collect()).unwrap_or_default()
}
