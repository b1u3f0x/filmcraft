//! Generate jobs: [`plan`] (nothing is sent), [`start`] (consent and budget gates, then the run on
//! an engine job thread) and [`poll`] (import into the AI Generated bin, sidecar, budget).
//!
//! Invariants:
//! - Agents need the person's OK already saved, and a budget reservation, before anything is
//!   sent. The reservation is charged to `ai-budget.json` (read fresh and saved under a lock
//!   shared by every FilmCraft process) on the session thread before the job thread starts, so
//!   two requests, in this process or another, cannot both pass the last of the budget, and a
//!   process that exits mid-job leaves the work counted.
//! - A job that reached the service stays charged even when it then fails, is cancelled or its
//!   result cannot be saved (the service may bill). Only a job that sent nothing is given back.
//! - Only whole files are imported: a result is written under a `.part` name and renamed when
//!   complete. A failed or cancelled job deletes every file it wrote.
//! - A result is imported only into the project that was open when the job started; when another
//!   project replaced it, the file and its sidecar stay on disk and the job says where.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use craft_ai_client::{AiClient, Plan};
use craft_ai_core::{AppId, ConsentLedger, CostEstimate, Disclosure, ErrorKind, Event, InputRole, JobState, Locality, Payload, PayloadKind};
use filmcraft_engine::Session;
use filmcraft_engine::jobs;
use filmcraft_engine::project::{BinEntry, BinId};
use serde_json::json;

use crate::budget::{Budget, Caller, Reservation, Work, budget_path, data_dir, today, work_for};
use crate::seedance::NAME as SEEDANCE;
use crate::seedance::{ASPECTS, MAX_SECONDS, MIN_SECONDS, PARAM_ASPECT, PARAM_SECONDS};
use crate::sidecar::{Sidecar, VERSION, write_sidecar};
use crate::state::{AiState, current_factory, state};
use crate::tools::{ANIMATE, APP};

/// The bin results go to when the request names none.
pub const BIN: &str = "AI Generated";
/// The shape when none is given (`ai.generate`, a sidecar without one).
pub const DEFAULT_ASPECT: &str = "9:16";
/// Clip length when the request gives none.
pub const DEFAULT_SECONDS: u32 = 5;
/// The longest a job is waited for before it is asked to stop.
const LIMIT: Duration = Duration::from_secs(15 * 60);
/// Finished jobs `ai.jobs` remembers.
const KEEP_RECORDS: usize = 100;

/// How many settled jobs' results [`finished`] keeps for their callers.
const KEEP_OUTCOMES: usize = 64;

/// What to make.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Picture,
    Clip,
}

/// One Generate… request, from the window or an agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GenerateRequest {
    pub kind: Kind,
    pub prompt: String,
    /// The first frame of a clip (then the `animate-picture` tool is used).
    pub start: Option<PathBuf>,
    /// The last frame of a clip; needs `start`.
    pub end: Option<PathBuf>,
    /// `16:9`, `9:16` or `1:1`.
    pub aspect: String,
    /// Clip length, 4 to 12 (5 when not given).
    pub seconds: Option<u32>,
    /// The bin to import into (the AI Generated bin when `None` or gone).
    pub bin: Option<u64>,
    /// The item this one is another take of (kept in the sidecar).
    pub regenerate_of: Option<u64>,
    /// The folder to save results in, instead of the AI Generated folder (Drama Studio keeps its
    /// pictures in its series folder). Made when missing.
    pub dir: Option<PathBuf>,
}

impl GenerateRequest {
    /// The same request with the start and end pictures made absolute (against the working
    /// directory), so a sidecar never keeps a relative path.
    #[must_use]
    pub fn with_absolute_paths(mut self) -> Self {
        for p in [&mut self.start, &mut self.end, &mut self.dir].into_iter().flatten() {
            if let Ok(abs) = std::path::absolute(&*p) {
                *p = abs;
            }
        }
        self
    }
}

/// What a request would do. Nothing has been sent.
#[derive(Clone, Debug)]
pub struct PlanView {
    pub tool: String,
    /// The connection, as the person named it.
    pub service: String,
    /// The model id.
    pub model: String,
    pub disclosure: Disclosure,
    pub estimate: Option<CostEstimate>,
    /// True when the person's OK on record does not cover this.
    pub needs_consent: bool,
    /// What it costs from the agent budget.
    pub work: Work,
    /// True when the shape and length are sent: only clips, and only to a service that takes
    /// them (FilmCraft's Seedance). Otherwise the service picks them.
    pub shape_and_length: bool,
}

/// What the job thread hands back: the saved files, or why there are none.
pub type Outputs = Arc<Mutex<Option<Result<Vec<PathBuf>, String>>>>;

/// A started job, kept in [`AiState::pending`] until [`poll`] imports it.
pub struct PendingJob {
    /// The engine job id.
    pub job: u64,
    pub request: GenerateRequest,
    pub tool: String,
    pub reservation: Reservation,
    pub outputs: Outputs,
    /// Set once the request may have reached the service: the reservation is then charged.
    pub submitted: Arc<AtomicBool>,
    pub service: String,
    pub model: String,
    pub started: Instant,
    /// `Session::document_epoch` when the job started: the result is imported only into that
    /// project.
    pub epoch: u64,
    /// The shape and length were sent (see [`PlanView::shape_and_length`]).
    pub shape_and_length: bool,
}

/// A finished job, as `ai.jobs` reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobRecord {
    pub job: u64,
    /// `done`, `failed` or `cancelled`.
    pub state: &'static str,
    pub items: Vec<u64>,
    pub message: String,
}

/// The tool for a request: pictures use `generate-image`, clips from a start picture
/// `animate-picture`, other clips `generate-video`.
pub fn tool_for(req: &GenerateRequest) -> &'static str {
    match (req.kind, &req.start) {
        (Kind::Picture, _) => "generate-image",
        (Kind::Clip, Some(_)) => ANIMATE,
        (Kind::Clip, None) => "generate-video",
    }
}

/// Checks the request and asks the chosen model whether it can do it. Sends nothing.
///
/// # Errors
/// The sentence to show: a bad request, AI not set up, or the model cannot do it.
pub fn plan(s: &mut Session, req: &GenerateRequest) -> Result<PlanView, String> {
    plan_inner(s, req).map(|(_, view)| view)
}

fn plan_inner(s: &mut Session, req: &GenerateRequest) -> Result<(Plan, PlanView), String> {
    check(req)?;
    let tool = tool_for(req);
    let st = state(s);
    let tools = st.tools.as_ref().map_err(|why| format!("AI is not available: {why}"))?;
    let mut request = tools.request(tool).ok_or("This tool is not part of the suite yet.")?;
    request = request.with_input(InputRole::Prompt, Payload::text(req.prompt.trim()));
    if req.kind == Kind::Clip {
        for picture in [&req.start, &req.end].into_iter().flatten() {
            request = request.with_input(InputRole::Source, inline_picture(picture)?);
        }
    }
    let mut plan = tools.plan(tool, request.clone())?;
    // Shape and length go only to a service known to take them; others refuse unknown params.
    let shape_and_length = req.kind == Kind::Clip && takes_shape_and_length(plan.provider());
    if shape_and_length {
        request = request.with_param(PARAM_ASPECT, json!(req.aspect)).with_param(PARAM_SECONDS, json!(req.seconds.unwrap_or(DEFAULT_SECONDS)));
        plan = tools.plan(tool, request)?;
    }
    // The OK on file now, so one withdrawn in another Craft app counts at once.
    let saved = saved_ledger(st);
    let view = PlanView {
        tool: tool.to_owned(),
        service: plan.connection_label().to_owned(),
        model: plan.model().as_str().to_owned(),
        disclosure: plan.disclosure().clone(),
        estimate: plan.estimate().cloned(),
        needs_consent: plan.needs_consent(&saved),
        work: work_for(tool, req.seconds),
        shape_and_length,
    };
    Ok((plan, view))
}

/// True for an adapter that takes FilmCraft's `aspect` and `seconds` params (FilmCraft's Seedance).
pub fn takes_shape_and_length(provider: &str) -> bool {
    provider.eq_ignore_ascii_case(SEEDANCE)
}

/// Refuses a request no model should get.
fn check(req: &GenerateRequest) -> Result<(), String> {
    if req.prompt.trim().is_empty() {
        return Err("Write a prompt first.".into());
    }
    if !ASPECTS.contains(&req.aspect.as_str()) {
        return Err(format!("The shape must be one of {}.", ASPECTS.join(", ")));
    }
    if req.seconds.is_some_and(|n| !(MIN_SECONDS..=MAX_SECONDS).contains(&u64::from(n))) {
        return Err(format!("A clip is {MIN_SECONDS} to {MAX_SECONDS} seconds long."));
    }
    if req.kind == Kind::Picture && (req.start.is_some() || req.end.is_some()) {
        return Err("Start and end pictures are for clips.".into());
    }
    if req.end.is_some() && req.start.is_none() {
        return Err("An end picture needs a start picture.".into());
    }
    Ok(())
}

/// The largest start or end picture sent.
pub const MAX_PICTURE_BYTES: u64 = 10 * 1024 * 1024;

/// Pictures read lately, by path, modification time and size, so editing the dialog does not read
/// the same file again and again.
static PICTURES: Mutex<Vec<(PathBuf, std::time::SystemTime, u64, Payload)>> = Mutex::new(Vec::new());

/// A start or end picture, sent inline (the Seedance adapter takes no `file:` links). Only a PNG,
/// JPEG or WebP file (by its contents) of at most [`MAX_PICTURE_BYTES`] is read.
fn inline_picture(path: &Path) -> Result<Payload, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{} is not a picture file.", path.display()));
    }
    let len = meta.len();
    if len > MAX_PICTURE_BYTES {
        return Err(format!("{} is too large to send ({} MB; the most is {} MB).", path.display(), len.div_ceil(1024 * 1024), MAX_PICTURE_BYTES / 1024 / 1024));
    }
    let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
    if let Some((.., payload)) = lock(&PICTURES).iter().find(|(p, m, l, _)| p == path && *m == modified && *l == len) {
        return Ok(payload.clone());
    }
    let data = std::fs::read(path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
    let media_type = sniff_picture(&data).ok_or_else(|| format!("{}: start and end pictures must be PNG, JPEG or WebP.", path.display()))?;
    let payload = Payload::inline(media_type, data).map_err(|e| e.message)?;
    let mut cache = lock(&PICTURES);
    cache.retain(|(p, ..)| p != path);
    cache.push((path.to_path_buf(), modified, len, payload.clone()));
    let over = cache.len().saturating_sub(2);
    cache.drain(..over);
    Ok(payload)
}

/// The media type of a PNG, JPEG or WebP file, from its first bytes.
fn sniff_picture(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if data.len() >= 12 && data.starts_with(b"RIFF") && &data[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// Starts a job on an engine job thread; its id. `Agent` needs the person's OK already saved and
/// a budget reservation; `Person` passes the ledger from the consent prompt (the session's
/// ledger when `None`). Nothing is sent when this fails.
///
/// # Errors
/// The sentence to show: a bad request, missing consent, over budget, AI not set up.
pub fn start(s: &mut Session, req: GenerateRequest, caller: Caller, ledger_for_job: Option<ConsentLedger>) -> Result<u64, String> {
    let req = req.with_absolute_paths();
    let (plan, view) = plan_inner(s, &req)?;
    let ledger = match caller {
        Caller::Agent => {
            // Only what the person saved counts; agents never add to it.
            let saved = saved_ledger(state(s));
            if plan.needs_consent(&saved) {
                return Err(format!("FilmCraft needs your OK in the window before agents can use {}", view.service));
            }
            saved
        }
        Caller::Person => {
            // the OK on file now (one withdrawn in another Craft app counts), unless the prompt
            // just gave one for this job
            let ledger = ledger_for_job.unwrap_or_else(|| saved_ledger(state(s)));
            if plan.needs_consent(&ledger) {
                return Err(format!("FilmCraft needs your OK before sending this to {}", view.service));
            }
            ledger
        }
    };
    let dir = req.dir.clone().unwrap_or_else(|| output_dir(s));
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not make the folder {}: {e}", dir.display()))?;
    let factory = current_factory().with_media_dir(&dir).map_err(|e| e.message)?;
    let app = AppId::new(APP).map_err(|e| e.to_string())?;
    let client = AiClient::standard(app).map_err(|e| e.message)?.with_factory(factory);

    // Charged here, on the session thread, before the job thread exists, to the file every
    // FilmCraft process shares.
    let (reservation, saved) = Budget::reserve_at(&budget_path(), caller, view.work, today())?;
    if let Some(b) = saved {
        state(s).budget = b;
    }
    let label = match req.kind {
        Kind::Picture => "Generating picture",
        Kind::Clip => "Generating clip",
    };
    let job = jobs::new_job(s, label.to_owned());
    let outputs = Outputs::default();
    let submitted = Arc::new(AtomicBool::new(false));
    let run =
        Run { client, plan, ledger, stem: file_stem(&req.prompt), dir, progress: job.progress.clone(), outputs: outputs.clone(), submitted: submitted.clone() };
    match jobs::spawn(s, job, false, "ai-generate", move || run.go()) {
        Ok(id) => {
            let pending = PendingJob {
                job: id,
                request: req,
                tool: view.tool,
                reservation,
                outputs,
                submitted,
                service: view.service,
                model: view.model,
                started: Instant::now(),
                epoch: s.document_epoch,
                shape_and_length: view.shape_and_length,
            };
            state(s).pending.push(pending);
            Ok(id)
        }
        Err(e) => {
            give_back(s, reservation);
            Err(e.to_string())
        }
    }
}

/// The person's saved agreements, read from the consent file now (empty when there is no AI
/// client or no file).
pub fn saved_ledger(st: &AiState) -> ConsentLedger {
    st.tools.as_ref().ok().and_then(|t| t.client().consent_file()).map(|f| f.load_or_empty()).unwrap_or_default()
}

/// Gives back the work of a job that sent nothing; a failure is logged (the work stays charged,
/// which errs on the safe side).
fn give_back(s: &mut Session, r: Reservation) {
    match Budget::release_at(&budget_path(), r) {
        Ok(Some(b)) => {
            if let Some(st) = s.extensions.get_mut::<AiState>() {
                st.budget = b;
            }
        }
        Ok(None) => {}
        Err(e) => log::warn!("AI: could not give back unused agent budget: {e}"),
    }
}

/// True while generate jobs of this session are running or not yet imported.
pub fn has_pending(s: &Session) -> bool {
    s.extensions.get::<AiState>().is_some_and(|st| !st.pending.is_empty())
}

/// Polls until every generate job of this session has ended and been imported, or `limit` passed;
/// true when none is left. For a process about to exit (the CLI, a headless MCP session), so
/// results are imported rather than lost.
pub fn wait_idle(s: &mut Session, limit: Duration) -> bool {
    let t0 = Instant::now();
    loop {
        poll(s);
        if !has_pending(s) {
            return true;
        }
        if t0.elapsed() >= limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// How long [`wait_idle`] should wait at most: the time limit of the longest job, and a little.
pub const WAIT_IDLE_LIMIT: Duration = Duration::from_secs(16 * 60);

/// `<project folder>/AI Generated` for a saved project, else `<data folder>/AI Generated`;
/// always absolute, never the working directory.
pub fn output_dir(s: &Session) -> PathBuf {
    let project = s.path.as_deref().and_then(|p| std::path::absolute(p).ok()).and_then(|p| p.parent().map(|d| d.join(BIN)));
    project.unwrap_or_else(|| {
        let data = data_dir();
        std::path::absolute(&data).unwrap_or(data).join(BIN)
    })
}

/// The first 40 characters of the prompt that are safe in a file name on every system.
pub fn file_stem(prompt: &str) -> String {
    let safe: String = prompt.chars().filter(|c| !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')).collect();
    let words = safe.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = words.chars().take(40).collect();
    let stem = short.trim_end_matches(['.', ' ']).trim_start();
    if stem.is_empty() { "AI".to_owned() } else { stem.to_owned() }
}

type Progress = Arc<filmcraft_engine::export::Progress>;

/// True once the person or an agent asked the engine job to stop.
fn cancelled(p: &Progress) -> bool {
    p.cancel.load(Ordering::Relaxed)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One job, moved to its thread.
struct Run {
    client: AiClient,
    plan: Plan,
    ledger: ConsentLedger,
    stem: String,
    dir: PathBuf,
    progress: Progress,
    outputs: Outputs,
    submitted: Arc<AtomicBool>,
}

impl Run {
    fn go(self) {
        let result = self.produce();
        *lock(&self.progress.status) = if result.is_ok() { "Importing…".to_owned() } else { "Ending…".to_owned() };
        *lock(&self.outputs) = Some(result);
    }

    /// Sends the job, waits for it and saves its results; the saved files.
    fn produce(&self) -> Result<Vec<PathBuf>, String> {
        if cancelled(&self.progress) {
            return Err("Cancelled.".into());
        }
        let job = match self.client.start(&self.plan, &self.ledger) {
            Ok(job) => job,
            Err(e) => {
                // A send that broke off may still have reached the service.
                if matches!(e.kind, ErrorKind::Network | ErrorKind::Provider | ErrorKind::Internal) {
                    self.submitted.store(true, Ordering::SeqCst);
                }
                return Err(e.message);
            }
        };
        self.submitted.store(true, Ordering::SeqCst);
        let waited = Arc::new(AtomicBool::new(false));
        let watcher = {
            let (job, progress, waited) = (job.clone(), self.progress.clone(), waited.clone());
            std::thread::Builder::new().name("ai-generate-cancel".into()).spawn(move || {
                while !waited.load(Ordering::SeqCst) {
                    if cancelled(&progress) {
                        if let Err(e) = job.cancel() {
                            log::warn!("AI: the service did not stop the job: {}", e.message);
                        }
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            })
        };
        if let Err(e) = &watcher {
            log::warn!("AI: no cancel watcher for this job: {e}");
        }
        let step = match self.plan.disclosure().locality {
            Locality::Remote => Duration::from_millis(500),
            Locality::Local => Duration::from_millis(50),
        };
        let finished = job.wait(step, LIMIT);
        waited.store(true, Ordering::SeqCst);
        if let Ok(w) = watcher {
            let _ = w.join();
        }
        let finished = finished.map_err(|e| match job.cancel() {
            Ok(()) => e.message,
            Err(_) => format!("{} It could not be stopped, so it may still be running.", e.message),
        })?;
        let notices: Vec<String> =
            finished.events.iter().filter_map(|e| if let Event::Notice { message } = e { Some(message.clone()) } else { None }).collect();
        let with_notices = |msg: String| if notices.is_empty() { msg } else { format!("{msg} {}", notices.join(" ")) };
        let outputs: Vec<Payload> = finished.events.into_iter().filter_map(|e| if let Event::Output(o) = e { Some(o.payload) } else { None }).collect();
        let stop = match finished.state {
            JobState::Succeeded if cancelled(&self.progress) => Some("Cancelled.".to_owned()),
            JobState::Succeeded => None,
            JobState::Failed { error } => Some(error.message),
            JobState::Cancelled => Some("Cancelled.".to_owned()),
            _ => Some("The job did not finish.".to_owned()),
        };
        if let Some(why) = stop {
            self.remove_handles(&outputs);
            return Err(with_notices(why));
        }
        let written = self.save(&outputs).map_err(with_notices)?;
        if cancelled(&self.progress) {
            remove_files(&written);
            return Err(with_notices("Cancelled.".into()));
        }
        Ok(written)
    }

    /// Saves every picture or clip under its final name. On any failure nothing is kept.
    fn save(&self, outputs: &[Payload]) -> Result<Vec<PathBuf>, String> {
        let media: Vec<&Payload> = outputs.iter().filter(|p| matches!(p.kind(), PayloadKind::Image | PayloadKind::Video)).collect();
        if media.is_empty() {
            return Err("The service sent back no picture or clip.".into());
        }
        let mut written = Vec::new();
        for payload in media {
            match self.save_one(payload) {
                Ok(path) => written.push(path),
                Err(why) => {
                    remove_files(&written);
                    self.remove_handles(outputs);
                    return Err(why);
                }
            }
        }
        Ok(written)
    }

    /// Saves one result: written under the claimed `.part` name, then renamed to its final name
    /// once complete, so a crash never leaves a partial file under a media name.
    fn save_one(&self, payload: &Payload) -> Result<PathBuf, String> {
        let failed = |e: std::io::Error| format!("Could not save the result in {}: {e}", self.dir.display());
        let (part, path) = match payload {
            Payload::Inline { media_type, data } => {
                let (part, path) = claim(&self.dir, &self.stem, extension(media_type.as_str())).map_err(failed)?;
                std::fs::write(&part, data).map_err(|e| {
                    remove_files(std::slice::from_ref(&part));
                    failed(e)
                })?;
                (part, path)
            }
            Payload::Handle(h) => {
                let Some(src) = local_file(&h.uri) else {
                    return Err("The result could not be downloaded (the link may have expired, or the disk is full), so nothing was imported. The service still counts it as done.".into());
                };
                let ext = src.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_else(|| extension(h.media_type.as_str()).to_owned());
                let (part, path) = claim(&self.dir, &self.stem, &ext).map_err(failed)?;
                // A copy the media layer saved in our folder is moved; anything else is copied.
                let moved = if src.parent() == Some(self.dir.as_path()) { std::fs::rename(&src, &part) } else { std::fs::copy(&src, &part).map(|_| ()) };
                moved.map_err(|e| {
                    remove_files(std::slice::from_ref(&part));
                    failed(e)
                })?;
                (part, path)
            }
            Payload::Text { .. } => return Err("The service sent back text, not media.".into()),
        };
        std::fs::rename(&part, &path).map_err(|e| {
            remove_files(std::slice::from_ref(&part));
            failed(e)
        })?;
        Ok(path)
    }

    /// Deletes the copies the media layer saved in our folder for outputs that will not be used.
    fn remove_handles(&self, outputs: &[Payload]) {
        for payload in outputs {
            if let Payload::Handle(h) = payload
                && let Some(src) = local_file(&h.uri)
                && src.parent() == Some(self.dir.as_path())
            {
                remove_files(&[src]);
            }
        }
    }
}

/// The path of a `file:` link; `None` for a hosted link.
fn local_file(uri: &str) -> Option<PathBuf> {
    url::Url::parse(uri).ok().filter(|u| u.scheme() == "file").and_then(|u| u.to_file_path().ok())
}

fn remove_files(paths: &[PathBuf]) {
    for p in paths {
        if let Err(e) = std::fs::remove_file(p)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("AI: could not delete {}: {e}", p.display());
        }
    }
}

/// Takes the first free `<stem> <n>.<ext>` in `dir` by creating `<stem> <n>.<ext>.part` empty,
/// so two jobs never pick the same name; (the `.part` file, the final name).
fn claim(dir: &Path, stem: &str, ext: &str) -> std::io::Result<(PathBuf, PathBuf)> {
    for n in 1..=10_000u32 {
        let path = dir.join(format!("{stem} {n}.{ext}"));
        if path.exists() {
            continue;
        }
        let part = dir.join(format!("{stem} {n}.{ext}.part"));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&part) {
            // the final name may have been taken between the check and the claim
            Ok(_) if path.exists() => remove_files(std::slice::from_ref(&part)),
            Ok(_) => return Ok((part, path)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("no free file name"))
}

/// The usual file extension for a media type.
fn extension(media_type: &str) -> &str {
    match media_type {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "video/mp4" => "mp4",
        "video/quicktime" => "mov",
        "video/webm" => "webm",
        other => other.split_once('/').map(|(_, sub)| sub).filter(|sub| sub.chars().all(|c| c.is_ascii_alphanumeric())).unwrap_or("bin"),
    }
}

/// Imports finished jobs, writes their sidecars and settles their budget. Registered as the AI
/// poller; does nothing until the AI state exists.
pub fn poll(s: &mut Session) {
    let Some(st) = s.extensions.get_mut::<AiState>() else { return };
    if st.pending.is_empty() {
        return;
    }
    let mut keep = Vec::new();
    for p in std::mem::take(&mut st.pending) {
        let job = s.jobs.iter().find(|j| j.id == p.job).map(|j| (j.progress.clone(), j.result.clone()));
        let out = lock(&p.outputs).take();
        let out = match out {
            Some(out) => out,
            // The thread ended without an answer (it panicked) or the job record is gone.
            None if job.as_ref().is_none_or(|(prog, _)| prog.finished.load(Ordering::Acquire)) => Err("The job stopped unexpectedly.".into()),
            None => {
                keep.push(p);
                continue;
            }
        };
        settle(s, p, out, job);
    }
    if let Some(st) = s.extensions.get_mut::<AiState>() {
        keep.append(&mut st.pending);
        st.pending = keep;
    }
}

type EngineJob = (Progress, Arc<jobs::JobResult>);

fn settle(s: &mut Session, p: PendingJob, out: Result<Vec<PathBuf>, String>, job: Option<EngineJob>) {
    let stopped = job.as_ref().is_some_and(|(prog, _)| cancelled(prog));
    let mut saved: Option<Vec<(PathBuf, Option<u64>)>> = None;
    let (state_word, items, message) = match out {
        Ok(paths) if stopped => {
            remove_files(&paths);
            ("cancelled", Vec::new(), "Cancelled.".to_owned())
        }
        // another project replaced the one the job was for: its result stays on disk
        Ok(paths) if p.epoch != s.document_epoch => {
            write_sidecars(&p, &paths);
            saved = Some(paths.iter().map(|f| (f.clone(), None)).collect());
            let list: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
            ("done", Vec::new(), format!("Saved to {}; not imported because the project was closed.", list.join(", ")))
        }
        Ok(paths) => match import(s, &p, &paths) {
            Ok(items) => {
                saved = Some(paths.iter().map(|f| (f.clone(), item_for(s, &items, f))).collect());
                let what = if p.request.kind == Kind::Picture { "picture" } else { "clip" };
                ("done", items, format!("Generated {what} ({})", p.service))
            }
            Err(e) => ("failed", Vec::new(), e),
        },
        Err(e) if stopped => ("cancelled", Vec::new(), e),
        Err(e) => ("failed", Vec::new(), e),
    };
    // A job that may have reached the service stays charged (it was charged when it started).
    if !p.submitted.load(Ordering::SeqCst) {
        give_back(s, p.reservation);
    }
    if let Some(st) = s.extensions.get_mut::<AiState>() {
        st.records.push(JobRecord { job: p.job, state: state_word, items, message: message.clone() });
        let over = st.records.len().saturating_sub(KEEP_RECORDS);
        st.records.drain(..over);
        st.outcomes.push((p.job, saved.ok_or_else(|| message.clone())));
        let over = st.outcomes.len().saturating_sub(KEEP_OUTCOMES);
        st.outcomes.drain(..over);
    }
    if let Some((prog, result)) = job
        && !prog.finished.load(Ordering::Acquire)
    {
        let r = if state_word == "done" { Ok(message) } else { Err(message) };
        jobs::finish(&prog, &result, r, p.started);
    }
}

/// The imported item among `items` whose media is the file `path`.
fn item_for(s: &Session, items: &[u64], path: &Path) -> Option<u64> {
    items.iter().copied().find(|&i| {
        s.project.item(filmcraft_engine::project::ItemId(i)).and_then(|it| it.as_media()).is_some_and(|m| match &m.media {
            filmcraft_engine::project::MediaRef::File { path: p } => Path::new(p) == path,
            _ => false,
        })
    })
}

/// A settled job's saved files, each with the item it was imported as (`None` when its project
/// was closed first), or why it ended without files. Reported once; `None` while the job runs, once
/// taken, or for a job that is not a generate job.
pub fn finished(s: &mut Session, job: u64) -> Option<Result<Vec<(PathBuf, Option<u64>)>, String>> {
    let st = s.extensions.get_mut::<AiState>()?;
    let i = st.outcomes.iter().position(|(j, _)| *j == job)?;
    Some(st.outcomes.remove(i).1)
}

/// Writes what made each file beside it. The shape and length are kept only when they were sent.
fn write_sidecars(p: &PendingJob, paths: &[PathBuf]) {
    let created = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let r = &p.request;
    let sent = p.shape_and_length;
    let sidecar = Sidecar {
        version: VERSION,
        tool: p.tool.clone(),
        service: p.service.clone(),
        model: p.model.clone(),
        prompt: r.prompt.trim().to_owned(),
        start: r.start.clone(),
        end: r.end.clone(),
        aspect: sent.then(|| r.aspect.clone()),
        seconds: sent.then(|| r.seconds.unwrap_or(DEFAULT_SECONDS)),
        regenerate_of: r.regenerate_of,
        created,
    };
    for path in paths {
        if let Err(e) = write_sidecar(path, &sidecar) {
            log::warn!("AI: could not write the sidecar for {}: {e}", path.display());
        }
    }
}

/// Writes the sidecars, then imports the files into the request's bin or the AI Generated bin.
fn import(s: &mut Session, p: &PendingJob, paths: &[PathBuf]) -> Result<Vec<u64>, String> {
    write_sidecars(p, paths);
    let r = &p.request;
    let bin = target_bin(s, r.bin)?;
    let names: Vec<String> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    let v = s.execute("file.import", json!({"paths": names, "bin": bin})).map_err(|e| e.to_string())?;
    let items: Vec<u64> = v["items"].as_array().map(|a| a.iter().filter_map(serde_json::Value::as_u64).collect()).unwrap_or_default();
    if items.is_empty() {
        let errors: Vec<&str> = v["errors"].as_array().map(|a| a.iter().filter_map(serde_json::Value::as_str).collect()).unwrap_or_default();
        return Err(format!("The result was saved but could not be imported: {}", errors.join("; ")));
    }
    Ok(items)
}

/// `wanted` when that bin still exists, else the AI Generated bin under the root (made when
/// missing).
fn target_bin(s: &mut Session, wanted: Option<u64>) -> Result<u64, String> {
    if let Some(b) = wanted
        && s.project.root.find_bin(BinId(b)).is_some()
    {
        return Ok(b);
    }
    let found = s.project.root.children.iter().find_map(|c| match c {
        BinEntry::Bin(b) if b.name == BIN => Some(b.id.0),
        _ => None,
    });
    if let Some(b) = found {
        return Ok(b);
    }
    let v = s.execute("file.newBin", json!({"name": BIN})).map_err(|e| e.to_string())?;
    v["bin"].as_u64().ok_or_else(|| "Could not make the AI Generated bin.".to_owned())
}
