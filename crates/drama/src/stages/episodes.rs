//! Stage 2, Episodes: the outline split into episodes of about the target length, each but the
//! last ending on a hook when cliffhangers are on.

use filmcraft_engine::Result;
use filmcraft_engine::Session;
use filmcraft_engine::commands::CommandSpec;
use serde_json::Value;

use super::{REPLY_PROBLEM, Runner, answer, begin, with_series};
use crate::commands::{fail, unjournaled};
use crate::model::{Episode, Stage, Status};
use crate::prompts::{self, EpisodesReply};
use crate::state::{PendingStage, can_run, mark_changed, open_series};

/// Spoken words per second the length check assumes.
pub const WORDS_PER_SECOND: f32 = 2.5;

pub fn commands() -> Vec<CommandSpec> {
    vec![unjournaled("drama.splitEpisodes", "Split Drama Episodes", r#"{"wait":bool=false}"#, split_cmd)]
}

fn split_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let job = run(s, &Runner::agent()).map_err(fail)?;
    Ok(answer(s, Stage::Episodes, Some(job), p["wait"].as_bool().unwrap_or(false)))
}

/// Starts Episodes.
///
/// # Errors
/// No series open, Story not approved, or the job could not start.
pub fn run(s: &mut Session, runner: &Runner) -> std::result::Result<u64, String> {
    let (_, series) = open_series(s)?;
    can_run(series, Stage::Episodes)?;
    let prompt = prompts::render(
        "episodes",
        &[
            ("outline", &series.source.outline),
            ("target_seconds", &series.target_seconds.to_string()),
            ("cliffhanger", if series.cliffhanger { "yes" } else { "no" }),
        ],
    )?;
    begin(s, Stage::Episodes, prompt, None, 0, runner)
}

pub(super) fn apply(s: &mut Session, p: &PendingStage, text: &str) -> std::result::Result<(), String> {
    let reply: EpisodesReply = prompts::parse(text)?;
    with_series(s, &p.folder, |series| {
        if reply.episodes.is_empty() {
            return Err(format!("{REPLY_PROBLEM}there are no episodes"));
        }
        let target = series.target_seconds as f32 * WORDS_PER_SECOND;
        let last = reply.episodes.len() - 1;
        for (i, ep) in reply.episodes.iter().enumerate() {
            let words = ep.text.split_whitespace().count() as f32;
            if words < target * 0.5 || words > target * 2.0 {
                return Err(format!("{REPLY_PROBLEM}episode {} has {words} words; about {target:.0} words make {} seconds", i + 1, series.target_seconds));
            }
            if series.cliffhanger && i < last && ep.hook.trim().is_empty() {
                return Err(format!("{REPLY_PROBLEM}episode {} does not end on a hook", i + 1));
            }
        }
        // an episode found again keeps its shot list, voices and animatic versions until those run again
        let mut old = std::mem::take(&mut series.episodes);
        series.episodes = reply
            .episodes
            .into_iter()
            .enumerate()
            .map(|(i, e)| {
                let number = i as u32 + 1;
                let kept = old.iter_mut().find(|o| o.number == number).map(std::mem::take).unwrap_or_default();
                Episode { number, title: e.title, summary: e.summary, hook: e.hook, text: e.text, ..kept }
            })
            .collect();
        series.set_stage(Stage::Episodes, Status::Ready, "");
        mark_changed(series, Stage::Episodes);
        Ok(())
    })
}
