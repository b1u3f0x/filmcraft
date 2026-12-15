//! The stage commands (`drama.story`, `drama.splitEpisodes`, …), the Write jobs behind them and
//! the poller that saves their results.
//!
//! A stage's result is saved into the series it was started for (its folder), even when another
//! project is open by then. A reply that is not the JSON asked for is retried once with what was
//! wrong; a second bad reply fails the stage with the raw reply and changes nothing.

pub mod animatic;
pub mod cast;
pub mod episodes;
pub mod references;
pub mod shots;
pub mod story;
pub mod voices;

use std::path::Path;
use std::time::{Duration, Instant};

use filmcraft_ai::Caller;
use filmcraft_ai::core::ConsentLedger;
use filmcraft_engine::Session;
use filmcraft_engine::commands::CommandSpec;
use serde_json::{Value, json};

use crate::model::{Series, Stage, Status};
use crate::state::{PendingStage, check_epoch, open_series, save_open, state};
use crate::store;

/// The longest a stage command with `wait` blocks.
const WAIT_LIMIT: Duration = Duration::from_secs(11 * 60);

/// The stage commands.
pub fn commands() -> Vec<CommandSpec> {
    let mut v = Vec::new();
    v.extend(story::commands());
    v.extend(episodes::commands());
    v.extend(cast::commands());
    v.extend(references::commands());
    v.extend(shots::commands());
    v.extend(voices::commands());
    v.extend(animatic::commands());
    v
}

/// Who runs a stage, and the person's OK for this run if they gave one in the window.
#[derive(Clone, Debug)]
pub struct Runner {
    pub caller: Caller,
    pub ledger: Option<ConsentLedger>,
}

impl Runner {
    /// An agent or script: saved consent and the agent budget only.
    pub fn agent() -> Self {
        Self { caller: Caller::Agent, ledger: None }
    }

    /// The person in the window.
    pub fn person(ledger: Option<ConsentLedger>) -> Self {
        Self { caller: Caller::Person, ledger }
    }
}

/// Starts a Write job for `stage` on the open series and marks the stage running.
///
/// # Errors
/// No series open, or the job could not start (the stage is then marked failed).
pub(crate) fn begin(s: &mut Session, stage: Stage, prompt: String, episode: Option<u32>, pass: u8, runner: &Runner) -> Result<u64, String> {
    let (folder, series) = open_series(s)?;
    series.set_stage(stage, Status::Running, "Writing…");
    save_open(s)?;
    match filmcraft_ai::write::start(s, prompt.clone(), runner.caller, runner.ledger.clone()) {
        Ok(job) => {
            let p = PendingStage { job, stage, folder, attempt: 1, prompt, episode, pass, caller: runner.caller, ledger: runner.ledger.clone() };
            state(s).pending.push(p);
            Ok(job)
        }
        Err(why) => {
            let (_, series) = open_series(s)?;
            series.set_stage(stage, Status::Failed, why.clone());
            save_open(s)?;
            Err(why)
        }
    }
}

/// Changes the series saved in `folder`: the open one when it is that series (then saved), else
/// the one on disk. `change` works on a copy, so an error leaves the series as it was.
pub(crate) fn with_series<T>(s: &mut Session, folder: &Path, change: impl FnOnce(&mut Series) -> Result<T, String>) -> Result<T, String> {
    check_epoch(s);
    let st = state(s);
    if st.folder.as_deref() == Some(folder)
        && let Some(series) = st.series.as_mut()
    {
        let mut next = series.clone();
        let out = change(&mut next)?;
        *series = next;
        save_open(s)?;
        return Ok(out);
    }
    let mut series = store::load(folder)?;
    let out = change(&mut series)?;
    store::save(folder, &series)?;
    Ok(out)
}

/// Marks a stage failed in the series saved in `folder`.
fn fail(s: &mut Session, folder: &Path, stage: Stage, why: &str) {
    let r = with_series(s, folder, |series| {
        series.set_stage(stage, Status::Failed, why);
        Ok(())
    });
    if let Err(e) = r {
        log::warn!("Drama: could not record that {} failed: {e}", stage.label());
    }
}

/// What a stage does with its model reply: parses, checks and saves it, or says what was wrong.
/// `Ok(Some(next))` starts the stage's next pass with that prompt.
fn apply(s: &mut Session, p: &PendingStage, text: &str) -> Result<Option<String>, String> {
    match p.stage {
        Stage::Story => story::apply(s, p, text).map(|()| None),
        Stage::Episodes => episodes::apply(s, p, text).map(|()| None),
        Stage::Cast => cast::apply(s, p, text).map(|()| None),
        Stage::ShotList => shots::apply(s, p, text),
        other => Err(format!("{} has no model step", other.label())),
    }
}

/// Runs each frame: settles finished stage jobs.
pub fn poll(s: &mut Session) {
    check_epoch(s);
    references::poll(s);
    voices::poll(s);
    if state(s).pending.is_empty() {
        return;
    }
    let mut keep = Vec::new();
    for p in std::mem::take(&mut state(s).pending) {
        let Some(result) = filmcraft_ai::write::take(s, p.job) else {
            keep.push(p);
            continue;
        };
        // a job that failed is not retried; a reply that did not fit is, once
        let outcome = match result {
            Ok(text) => apply(s, &p, &text),
            Err(why) => Err(why),
        };
        match outcome {
            Ok(Some(next)) => match filmcraft_ai::write::start(s, next.clone(), p.caller, p.ledger.clone()) {
                Ok(job) => keep.push(PendingStage { job, attempt: 1, prompt: next, pass: p.pass + 1, ..p }),
                Err(why) => fail(s, &p.folder, p.stage, &why),
            },
            Ok(None) => {}
            Err(why) if p.attempt == 1 && is_reply_problem(&why) => {
                let retry =
                    format!("{}\n\nYour previous answer could not be used: {why}\n\nAnswer again with JSON only, in exactly the shape asked for.", p.prompt);
                match filmcraft_ai::write::start(s, retry, p.caller, p.ledger.clone()) {
                    Ok(job) => keep.push(PendingStage { job, attempt: 2, ..p }),
                    Err(e) => fail(s, &p.folder, p.stage, &e),
                }
            }
            Err(why) => fail(s, &p.folder, p.stage, &why),
        }
    }
    state(s).pending.extend(keep);
}

/// A reply problem (worth one retry), as opposed to a job that failed or was cancelled.
fn is_reply_problem(why: &str) -> bool {
    why.starts_with(REPLY_PROBLEM) || why.starts_with("The model's answer was not the JSON asked for")
}

/// How a checked reply that does not fit starts its message.
pub(crate) const REPLY_PROBLEM: &str = "The model's answer did not fit: ";

/// Waits until `stage` of the series in `folder` has no job running; its state then.
pub(crate) fn wait_stage(s: &mut Session, folder: &Path, stage: Stage) -> Value {
    let t0 = Instant::now();
    while (state(s).pending.iter().any(|p| p.stage == stage && p.folder == folder)
        || (stage == Stage::References && state(s).refs.iter().any(|r| r.folder == folder))
        || (stage == Stage::Voices && state(s).voices.iter().any(|r| r.folder == folder)))
        && t0.elapsed() < WAIT_LIMIT
    {
        s.poll_persistence();
        poll(s);
        std::thread::sleep(Duration::from_millis(20));
    }
    stage_value(s, folder, stage)
}

/// `{"stage","status","message"}` of `stage` in the series saved in `folder`.
pub(crate) fn stage_value(s: &mut Session, folder: &Path, stage: Stage) -> Value {
    let series = match state(s) {
        st if st.folder.as_deref() == Some(folder) && st.series.is_some() => st.series.clone(),
        _ => store::load(folder).ok(),
    };
    let (status, message) = series
        .and_then(|x| x.stages.iter().find(|st| st.stage == stage).map(|st| (st.status, st.message.clone())))
        .unwrap_or((Status::NotStarted, String::new()));
    json!({ "stage": stage.name(), "status": status, "message": message })
}

/// The answer of a stage command: its state after `wait`, else that it is running.
pub(crate) fn answer(s: &mut Session, stage: Stage, job: Option<u64>, wait: bool) -> Value {
    let folder = state(s).folder.clone();
    match (folder, job) {
        (Some(folder), Some(_)) if wait => wait_stage(s, &folder, stage),
        (Some(folder), None) => stage_value(s, &folder, stage),
        (_, job) => json!({ "stage": stage.name(), "status": "running", "job": job }),
    }
}
