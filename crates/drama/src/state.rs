//! The open series on a [`Session`], the stage gates and approval.

use std::path::PathBuf;

use filmcraft_ai::Caller;
use filmcraft_engine::Session;

use crate::model::{Series, Stage, Status};
use crate::store;

/// Drama Studio's state, one per [`Session`]; get it with [`state`].
#[derive(Default)]
pub struct DramaState {
    /// The open series' `.drama` folder.
    pub folder: Option<PathBuf>,
    /// The open series, as last saved.
    pub series: Option<Series>,
    /// The session's document epoch when the series was opened: a different one means another
    /// project replaced it, and the series is closed.
    pub epoch: u64,
    /// Stage jobs still running. Each carries its series folder, so its result is saved there even
    /// after another project was opened.
    pub pending: Vec<PendingStage>,
    /// Reference pictures still being made.
    pub refs: Vec<PendingRef>,
    /// Per series folder, why some reference pictures of the current run could not be made.
    pub ref_errors: Vec<(PathBuf, String)>,
    /// Voices runs in progress.
    pub voices: Vec<crate::stages::voices::VoiceRun>,
}

/// A reference picture job: one candidate for one outfit or location plate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingRef {
    pub job: u64,
    /// The series folder the picture belongs to.
    pub folder: PathBuf,
    pub target: RefTarget,
}

/// What a reference picture is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefTarget {
    Outfit { character: String, outfit: String },
    Plate { location: String },
}

/// A stage job waiting for its model reply.
#[derive(Clone, Debug)]
pub struct PendingStage {
    pub job: u64,
    pub stage: Stage,
    /// The series folder the result belongs to.
    pub folder: PathBuf,
    /// 1 for the first try, 2 for the one retry after a bad reply.
    pub attempt: u8,
    /// The prompt sent, for the retry.
    pub prompt: String,
    /// The episode a per-episode stage works on.
    pub episode: Option<u32>,
    /// Which pass of a several-pass stage (the shot list: 0 shots, 1 camera, 2 acting).
    pub pass: u8,
    /// Who started it: a retry or a next pass goes out under the same rules.
    pub caller: Caller,
    /// The person's OK given for this run in the window, if any.
    pub ledger: Option<filmcraft_ai::core::ConsentLedger>,
}

/// The session's drama state, built on first use.
pub fn state(s: &mut Session) -> &mut DramaState {
    s.extensions.get_or_insert_with(DramaState::default)
}

/// Closes the open series if another project replaced the one it belongs to.
pub(crate) fn check_epoch(s: &mut Session) {
    let epoch = s.document_epoch;
    let st = state(s);
    if st.series.is_some() && st.epoch != epoch {
        st.series = None;
        st.folder = None;
    }
}

/// The open series and its folder.
///
/// # Errors
/// When no series is open (or the project it belonged to was replaced).
pub fn open_series(s: &mut Session) -> Result<(PathBuf, &mut Series), String> {
    check_epoch(s);
    let st = state(s);
    match (&st.folder, &mut st.series) {
        (Some(folder), Some(series)) => Ok((folder.clone(), series)),
        _ => Err("No drama series is open: use drama.new or drama.open".into()),
    }
}

/// Saves the open series.
///
/// # Errors
/// No series is open, or it could not be written.
pub fn save_open(s: &mut Session) -> Result<(), String> {
    let (folder, series) = open_series(s)?;
    store::save(&folder, series)
}

/// Opens `series` (saved in `folder`) on the session.
pub(crate) fn set_open(s: &mut Session, folder: PathBuf, mut series: Series) {
    let epoch = s.document_epoch;
    let st = state(s);
    // a stage saved as running with no job here was left by a FilmCraft that closed
    let live = |stage: Stage| match stage {
        Stage::References => st.refs.iter().any(|r| r.folder == folder),
        Stage::Voices => st.voices.iter().any(|r| r.folder == folder),
        _ => st.pending.iter().any(|p| p.folder == folder && p.stage == stage),
    };
    for stage in Stage::ALL {
        if series.stage(stage) == Status::Running && !live(stage) {
            series.set_stage(stage, Status::Failed, "FilmCraft closed while this was running: run it again");
        }
    }
    st.folder = Some(folder);
    st.series = Some(series);
    st.epoch = epoch;
}

/// Whether `stage` may run now: the stage before it must be approved (Story has none).
///
/// # Errors
/// "Approve <previous stage> first".
pub fn can_run(series: &Series, stage: Stage) -> Result<(), String> {
    match stage.previous() {
        Some(prev) if series.stage(prev) != Status::Approved => Err(format!("Approve {} first", prev.label())),
        _ => Ok(()),
    }
}

/// Marks every stage after `stage` that had run (ready or approved) as stale: its results are kept
/// until it runs again.
pub fn mark_changed(series: &mut Series, stage: Stage) {
    let Some(at) = Stage::ALL.iter().position(|&s| s == stage) else { return };
    for later in &Stage::ALL[at + 1..] {
        if matches!(series.stage(*later), Status::Ready | Status::Approved) {
            series.set_stage(*later, Status::Stale, "An earlier stage changed: approve this as it is, or run it again");
        }
    }
}

/// Approves a ready stage, or a stale one as it is, opening the next. Approving is the person's:
/// agents are refused.
///
/// # Errors
/// An agent asked, no series is open, the stage is not ready, or the series could not be saved.
pub fn approve(s: &mut Session, stage: Stage, caller: Caller) -> Result<(), String> {
    if caller == Caller::Agent {
        return Err("Approving is yours: press Approve in Drama Studio".into());
    }
    let (_, series) = open_series(s)?;
    if !matches!(series.stage(stage), Status::Ready | Status::Stale) {
        return Err(format!("{} is not ready to approve", stage.label()));
    }
    can_run(series, stage)?;
    series.set_stage(stage, Status::Approved, "");
    save_open(s)
}
