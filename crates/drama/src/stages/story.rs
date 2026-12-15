//! Stage 1, Story: a pasted script is used as it is; an idea becomes an outline through Write.

use filmcraft_engine::Result;
use filmcraft_engine::Session;
use filmcraft_engine::commands::CommandSpec;
use serde_json::Value;

use super::{Runner, answer, begin, with_series};
use crate::commands::{bad, fail, unjournaled};
use crate::model::{Stage, Status};
use crate::prompts::{self, StoryReply};
use crate::state::{PendingStage, mark_changed, open_series, save_open};

pub fn commands() -> Vec<CommandSpec> {
    vec![unjournaled("drama.story", "Write Drama Story", r#"{"idea":str?,"script":str?,"style":str?,"wait":bool=false}"#, story_cmd)]
}

fn story_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let idea = p["idea"].as_str().map(str::to_owned);
    let script = p["script"].as_str().map(str::to_owned);
    let style = p["style"].as_str().map(str::to_owned);
    if idea.is_none() && script.is_none() {
        let (_, series) = open_series(s).map_err(fail)?;
        if series.source.idea.trim().is_empty() && series.source.script.trim().is_empty() {
            return Err(bad("drama.story", "need `idea` or `script`"));
        }
    }
    let job = run(s, idea, script, style, &Runner::agent()).map_err(fail)?;
    Ok(answer(s, Stage::Story, job, p["wait"].as_bool().unwrap_or(false)))
}

/// Runs Story: `Ok(None)` when a pasted script made it ready at once, else the Write job.
///
/// # Errors
/// No series is open, there is nothing to write from, or the job could not start.
pub fn run(s: &mut Session, idea: Option<String>, script: Option<String>, style: Option<String>, runner: &Runner) -> std::result::Result<Option<u64>, String> {
    let (_, series) = open_series(s)?;
    if let Some(idea) = idea {
        series.source.idea = idea;
    }
    if let Some(script) = script {
        series.source.script = script;
    }
    if let Some(style) = style {
        series.style = style;
    }
    if !series.source.script.trim().is_empty() {
        series.source.outline = series.source.script.clone();
        series.set_stage(Stage::Story, Status::Ready, "");
        mark_changed(series, Stage::Story);
        save_open(s)?;
        return Ok(None);
    }
    if series.source.idea.trim().is_empty() {
        return Err("Type an idea or paste a script first".into());
    }
    let prompt = prompts::render(
        "story",
        &[("title", &series.title), ("idea", &series.source.idea), ("style", &series.style), ("target_seconds", &series.target_seconds.to_string())],
    )?;
    begin(s, Stage::Story, prompt, None, 0, runner).map(Some)
}

pub(super) fn apply(s: &mut Session, p: &PendingStage, text: &str) -> std::result::Result<(), String> {
    let reply: StoryReply = prompts::parse(text)?;
    if reply.outline.trim().is_empty() {
        return Err(format!("{}the outline is empty", super::REPLY_PROBLEM));
    }
    with_series(s, &p.folder, |series| {
        series.source.outline = reply.outline;
        if !reply.logline.trim().is_empty() {
            series.logline = reply.logline;
        }
        if series.style.trim().is_empty() {
            series.style = reply.style;
        }
        series.set_stage(Stage::Story, Status::Ready, "");
        mark_changed(series, Stage::Story);
        Ok(())
    })
}
