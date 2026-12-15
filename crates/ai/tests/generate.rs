//! Generate jobs: planning, the budget and consent gates, the AI Generated bin, sidecars, cancel.
//!
//! A fake provider under the test service name `fakeai` stands in for every AI service: no network
//! is touched. `CRAFT_AI_DIR` (process-global, and `set_var` needs `unsafe`, which this workspace
//! forbids) is given to a child process of this test binary, one per test, as in `status.rs`. The
//! data folder is a temp folder too (`set_data_dir_for_tests`), so the real budget file is never
//! read or written.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use craft_ai_client::ProviderFactory;
use craft_ai_core::{
    AiError, AppId, Binding, CapabilityId, CapabilitySpec, ConnectionId, InputRole, JobId, JobSnapshot, JobState, ModelId, ModelInfo, Output, Payload,
    Provider, Request, RoleId,
};
use craft_ai_native::ConsentFile;
use craft_ai_native::shared::SharedStore;
use filmcraft_ai::generate::{self, GenerateRequest, Kind};
use filmcraft_ai::{Budget, Caller, budget_path};
use filmcraft_engine::Session;
use serde_json::{Value, json};

static ENV: Mutex<()> = Mutex::new(());
const CHILD: &str = "FILMCRAFT_AI_TEST_CHILD";

/// Runs `body` in a child process with `CRAFT_AI_DIR` set to a fresh temp folder (see the module
/// notes). In the child, the folder must be set before anything else runs.
fn with_ai_dir(name: &str, body: impl FnOnce(&Path)) {
    if std::env::var_os(CHILD).is_some() {
        let dir = std::env::var_os("CRAFT_AI_DIR").filter(|d| !d.is_empty()).map(PathBuf::from);
        let dir = dir.expect("CRAFT_AI_DIR must be set in the child");
        filmcraft_ai::set_data_dir_for_tests(dir.join("data"));
        filmcraft_ai::set_factory_for_tests(fake_factory);
        filmcraft_ai::install();
        body(&dir);
        return;
    }
    let _guard = ENV.lock().unwrap_or_else(PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(std::env::current_exe().unwrap())
        .args([name, "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD, "1")
        .env("CRAFT_AI_DIR", dir.path())
        .output()
        .unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && text.contains("1 passed"), "child test {name} failed:\n{text}");
}

// ---- the fake provider -------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Finishes at once with a picture.
    Picture,
    /// Finishes with a hosted link that cannot be downloaded (a loopback address is refused).
    BadLink,
    /// Runs until cancelled, then reports Cancelled.
    Hang,
    /// Runs until cancelled, then finishes anyway with a picture (the service could not stop).
    FinishAfterCancel,
}

static MODE: Mutex<Mode> = Mutex::new(Mode::Picture);
static SUBMITS: AtomicUsize = AtomicUsize::new(0);
static CANCELLED: AtomicBool = AtomicBool::new(false);
static LAST: Mutex<Option<Request>> = Mutex::new(None);

fn set_mode(m: Mode) {
    *MODE.lock().unwrap_or_else(PoisonError::into_inner) = m;
}

fn last_request() -> Request {
    LAST.lock().unwrap_or_else(PoisonError::into_inner).clone().expect("a request was sent")
}

fn png() -> Vec<u8> {
    filmcraft_testkit::golden::encode_png(&filmcraft_testkit::golden::Rgba8::new(16, 16, vec![200; 16 * 16 * 4])).unwrap()
}

struct Fake;

fn picture() -> JobSnapshot {
    let mut snap = JobSnapshot::new(JobState::Succeeded);
    snap.events.push(craft_ai_core::Event::Output(Output { payload: Payload::inline("image/png", png()).unwrap(), label: None }));
    snap
}

impl Provider for Fake {
    fn models(&self) -> Result<Vec<ModelInfo>, AiError> {
        Ok(vec![model()])
    }
    fn submit(&self, _: &ModelId, request: &Request) -> Result<JobId, AiError> {
        SUBMITS.fetch_add(1, Ordering::SeqCst);
        CANCELLED.store(false, Ordering::SeqCst);
        *LAST.lock().unwrap_or_else(PoisonError::into_inner) = Some(request.clone());
        JobId::new("fake-1").map_err(|e| AiError::invalid(e.to_string()))
    }
    fn poll(&self, _: &JobId) -> Result<JobSnapshot, AiError> {
        let mode = *MODE.lock().unwrap_or_else(PoisonError::into_inner);
        let cancelled = CANCELLED.load(Ordering::SeqCst);
        Ok(match mode {
            Mode::Picture => picture(),
            Mode::BadLink => {
                let mut snap = JobSnapshot::new(JobState::Succeeded);
                snap.events
                    .push(craft_ai_core::Event::Output(Output { payload: Payload::handle("https://127.0.0.1:9/result.png", "image/png", None)?, label: None }));
                snap
            }
            Mode::Hang if cancelled => JobSnapshot::new(JobState::Cancelled),
            Mode::FinishAfterCancel if cancelled => picture(),
            Mode::Hang | Mode::FinishAfterCancel => JobSnapshot::new(JobState::Running { percent: None }),
        })
    }
    fn cancel(&self, _: &JobId) -> Result<(), AiError> {
        CANCELLED.store(true, Ordering::SeqCst);
        Ok(())
    }
}

fn fake_factory() -> ProviderFactory {
    let mut f = ProviderFactory::standard();
    f.register("fakeai", |_, _| Ok(Arc::new(Fake) as Arc<dyn Provider>));
    f
}

fn model() -> ModelInfo {
    ModelInfo::new(ModelId::new("fake-model").unwrap(), "Fake model")
        .with(CapabilitySpec::new(CapabilityId::parse("image.generate").unwrap()).accepting(InputRole::Prompt, 1).requiring(InputRole::Prompt))
        .with(
            CapabilitySpec::new(CapabilityId::parse("video.generate").unwrap())
                .accepting(InputRole::Prompt, 1)
                .accepting(InputRole::Source, 2)
                .requiring(InputRole::Prompt),
        )
}

/// Builds the AI state (which declares `animate-picture`), then adds a remote `fakeai`
/// connection to the temp AI folder and binds all three tools to it.
fn setup(s: &mut Session) {
    filmcraft_ai::state(s);
    let connection = serde_json::from_value(json!({
        "id": "fake", "label": "Fake AI", "provider": "fakeai", "endpoint": "https://fake.example",
        "locality": "remote", "auth": {"kind": "none"}, "billing": "metered",
        "models": [serde_json::to_value(model()).unwrap()],
    }))
    .unwrap();
    SharedStore::at_default_location()
        .unwrap()
        .update(|store| {
            store.connections.push(connection);
            for tool in filmcraft_ai::TOOLS {
                store.defaults.push(Binding {
                    role: RoleId::new(tool).unwrap(),
                    connection: ConnectionId::new("fake").unwrap(),
                    model: ModelId::new("fake-model").unwrap(),
                });
            }
        })
        .unwrap();
}

/// Saves the person's OK for `req` (what agents need on file).
fn grant_saved(s: &mut Session, req: &GenerateRequest) {
    let view = generate::plan(s, req).unwrap();
    let file = ConsentFile::at_default_location(&AppId::new("filmcraft").unwrap()).unwrap();
    let mut ledger = file.load_or_empty();
    ledger.grant(&view.disclosure);
    file.save(&ledger).unwrap();
}

/// The person's OK for one job, not saved.
fn ledger_for(s: &mut Session, req: &GenerateRequest) -> craft_ai_core::ConsentLedger {
    let view = generate::plan(s, req).unwrap();
    let mut ledger = craft_ai_core::ConsentLedger::default();
    ledger.grant(&view.disclosure);
    ledger
}

fn set_budget(s: &mut Session, images: u32, seconds: u32) {
    let b = &mut filmcraft_ai::state(s).budget;
    b.images = images;
    b.video_seconds = seconds;
}

fn req(kind: Kind, prompt: &str) -> GenerateRequest {
    GenerateRequest { kind, prompt: prompt.into(), start: None, end: None, aspect: "9:16".into(), seconds: None, bin: None, regenerate_of: None }
}

fn save_project(s: &mut Session, dir: &Path) -> PathBuf {
    let proj = dir.join("project");
    std::fs::create_dir_all(&proj).unwrap();
    s.execute("file.saveAs", json!({"path": proj.join("film.fcproj").to_string_lossy()})).unwrap();
    proj
}

/// Polls until `job` is no longer running in `ai.jobs`; its entry.
fn wait_job(s: &mut Session, job: u64) -> Value {
    let t0 = Instant::now();
    loop {
        s.poll_persistence();
        let v = s.execute("ai.jobs", json!({})).unwrap();
        if let Some(j) = v["jobs"].as_array().unwrap().iter().find(|j| j["job"] == json!(job))
            && j["state"] != json!("running")
        {
            return j.clone();
        }
        assert!(t0.elapsed() < Duration::from_secs(30), "job {job} did not end: {v}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn ai_bin(s: &Session) -> Option<u64> {
    s.project.root.children.iter().find_map(|c| match c {
        filmcraft_project::BinEntry::Bin(b) if b.name == "AI Generated" => Some(b.id.0),
        _ => None,
    })
}

fn bin_items(s: &Session, bin: u64) -> Vec<u64> {
    let mut out = Vec::new();
    if let Some(b) = s.project.root.find_bin(filmcraft_project::BinId(bin)) {
        b.all_items(&mut out);
    }
    out.into_iter().map(|i| i.0).collect()
}

fn media_path(s: &Session, item: u64) -> PathBuf {
    match &s.project.item(filmcraft_project::ItemId(item)).unwrap().as_media().unwrap().media {
        filmcraft_project::MediaRef::File { path } => PathBuf::from(path),
        other => panic!("not a file: {other:?}"),
    }
}

/// Files in `dir` (none when it does not exist).
fn files_in(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default()
}

// ---- tests -------------------------------------------------------------------------------------

#[test]
fn ai_commands_are_registered() {
    with_ai_dir("ai_commands_are_registered", |_| {
        for id in ["ai.status", "ai.tools", "ai.generate", "ai.plan", "ai.jobs", "ai.cancel", "ai.regenerate", "ai.openGenerate"] {
            assert!(filmcraft_engine::commands::find(id).is_some(), "{id} is missing");
        }
    });
}

#[test]
fn person_generate_imports_into_ai_generated_bin() {
    with_ai_dir("person_generate_imports_into_ai_generated_bin", |dir| {
        let mut s = Session::default();
        setup(&mut s);
        let proj = save_project(&mut s, dir);
        let r = req(Kind::Picture, "A red fox: in the snow?");
        let ledger = ledger_for(&mut s, &r);
        let job = generate::start(&mut s, r, Caller::Person, Some(ledger)).unwrap();
        let done = wait_job(&mut s, job);
        assert_eq!(done["state"], json!("done"), "{done}");
        let bin = ai_bin(&s).expect("an AI Generated bin");
        let items = bin_items(&s, bin);
        assert_eq!(items.len(), 1);
        assert_eq!(done["items"], json!(items));
        let path = media_path(&s, items[0]);
        assert_eq!(path.parent().unwrap(), proj.join("AI Generated"));
        assert_eq!(path.file_name().unwrap().to_string_lossy(), "A red fox in the snow 1.png");
        // The person is never charged against the agent budget.
        assert_eq!(filmcraft_ai::state(&mut s).budget.used_images, 0);
        // A second job lands in the same bin under the next number.
        let r = req(Kind::Picture, "A red fox: in the snow?");
        let ledger = ledger_for(&mut s, &r);
        let job = generate::start(&mut s, r, Caller::Person, Some(ledger)).unwrap();
        assert_eq!(wait_job(&mut s, job)["state"], json!("done"));
        assert_eq!(ai_bin(&s), Some(bin));
        let items = bin_items(&s, bin);
        assert_eq!(items.len(), 2);
        assert_eq!(media_path(&s, items[1]).file_name().unwrap().to_string_lossy(), "A red fox in the snow 2.png");
    });
}

#[test]
fn sidecar_records_prompt_and_tool() {
    with_ai_dir("sidecar_records_prompt_and_tool", |dir| {
        let mut s = Session::default();
        setup(&mut s);
        save_project(&mut s, dir);
        let r = GenerateRequest { aspect: "16:9".into(), ..req(Kind::Picture, "lighthouse at dusk") };
        let ledger = ledger_for(&mut s, &r);
        let job = generate::start(&mut s, r, Caller::Person, Some(ledger)).unwrap();
        let done = wait_job(&mut s, job);
        let item = done["items"][0].as_u64().unwrap();
        let path = media_path(&s, item);
        let sidecar_file = PathBuf::from(format!("{}.ai.json", path.display()));
        let raw: Value = serde_json::from_slice(&std::fs::read(&sidecar_file).unwrap()).unwrap();
        assert_eq!(raw["version"], json!(1));
        assert_eq!(raw["tool"], json!("generate-image"));
        assert_eq!(raw["prompt"], json!("lighthouse at dusk"));
        assert_eq!(raw["aspect"], json!("16:9"));
        assert_eq!(raw["model"], json!("fake-model"));
        assert_eq!(raw["service"], json!("Fake AI"));
        assert!(raw["created"].as_u64().unwrap() > 1_700_000_000);
        assert!(raw.get("start").is_none() && raw.get("seconds").is_none(), "{raw}");
        let side = filmcraft_ai::sidecar::read_sidecar(&path).unwrap();
        assert_eq!(side.prompt, "lighthouse at dusk");
        assert_eq!(side.tool, "generate-image");
    });
}

#[test]
fn unsaved_project_writes_to_data_dir_not_cwd() {
    with_ai_dir("unsaved_project_writes_to_data_dir_not_cwd", |dir| {
        let cwd = std::env::current_dir().unwrap();
        let before = files_in(&cwd.join("AI Generated"));
        let mut s = Session::default();
        setup(&mut s);
        assert!(s.path.is_none());
        let r = req(Kind::Picture, "unsaved");
        let ledger = ledger_for(&mut s, &r);
        let job = generate::start(&mut s, r, Caller::Person, Some(ledger)).unwrap();
        let done = wait_job(&mut s, job);
        assert_eq!(done["state"], json!("done"), "{done}");
        let path = media_path(&s, done["items"][0].as_u64().unwrap());
        assert_eq!(path.parent().unwrap(), dir.join("data").join("AI Generated"));
        assert_eq!(std::env::current_dir().unwrap(), cwd);
        assert_eq!(files_in(&cwd.join("AI Generated")), before);
    });
}

#[test]
fn failed_download_imports_nothing_and_charges_budget() {
    with_ai_dir("failed_download_imports_nothing_and_charges_budget", |dir| {
        let mut s = Session::default();
        setup(&mut s);
        let proj = save_project(&mut s, dir);
        set_mode(Mode::BadLink);
        set_budget(&mut s, 2, 0);
        let r = req(Kind::Picture, "expired link");
        grant_saved(&mut s, &r);
        let v = s.execute("ai.generate", json!({"kind": "picture", "prompt": "expired link"})).unwrap();
        let done = wait_job(&mut s, v["job"].as_u64().unwrap());
        assert_eq!(done["state"], json!("failed"), "{done}");
        assert_eq!(done["items"], json!([]));
        let msg = done["message"].as_str().unwrap();
        assert!(msg.contains("could not be downloaded"), "{msg}");
        assert!(ai_bin(&s).is_none_or(|b| bin_items(&s, b).is_empty()));
        assert!(files_in(&proj.join("AI Generated")).is_empty(), "{:?}", files_in(&proj.join("AI Generated")));
        // The service did the work: it is charged, and the charge is saved.
        let b = &filmcraft_ai::state(&mut s).budget;
        assert_eq!((b.used_images, b.reserved.images), (1, 0));
        assert_eq!(Budget::load(&budget_path()).used_images, 1);
        assert!(budget_path().starts_with(dir));
    });
}

#[test]
fn agent_without_consent_is_refused_and_nothing_sent() {
    with_ai_dir("agent_without_consent_is_refused_and_nothing_sent", |_| {
        let mut s = Session::default();
        setup(&mut s);
        set_budget(&mut s, 5, 60);
        let before = filmcraft_ai::state(&mut s).budget.clone();
        let err = s.execute("ai.generate", json!({"kind": "picture", "prompt": "no ok"})).unwrap_err().to_string();
        assert!(err.contains("FilmCraft needs your OK in the window before agents can use Fake AI"), "{err}");
        assert_eq!(SUBMITS.load(Ordering::SeqCst), 0);
        assert_eq!(filmcraft_ai::state(&mut s).budget, before);
        // A grant only in memory (the person's last prompt) does not count for agents.
        let r = req(Kind::Picture, "no ok");
        filmcraft_ai::state(&mut s).ledger = ledger_for(&mut s, &r);
        assert!(s.execute("ai.generate", json!({"kind": "picture", "prompt": "no ok"})).is_err());
        assert_eq!(SUBMITS.load(Ordering::SeqCst), 0);
        assert!(filmcraft_ai::state(&mut s).pending.is_empty());
    });
}

#[test]
fn agent_over_budget_is_refused_with_amount_left() {
    with_ai_dir("agent_over_budget_is_refused_with_amount_left", |_| {
        let mut s = Session::default();
        setup(&mut s);
        grant_saved(&mut s, &req(Kind::Clip, "waves"));
        set_budget(&mut s, 0, 4);
        let err = s.execute("ai.generate", json!({"kind": "clip", "prompt": "waves", "seconds": 5})).unwrap_err().to_string();
        assert!(err.contains("0 pictures and 4 s of video left"), "{err}");
        assert_eq!(SUBMITS.load(Ordering::SeqCst), 0);
        let b = &filmcraft_ai::state(&mut s).budget;
        assert_eq!((b.used_video_seconds, b.reserved.video_seconds), (0, 0));
    });
}

#[test]
fn two_agent_jobs_cannot_exceed_budget() {
    with_ai_dir("two_agent_jobs_cannot_exceed_budget", |_| {
        let mut s = Session::default();
        setup(&mut s);
        grant_saved(&mut s, &req(Kind::Picture, "one"));
        set_budget(&mut s, 1, 0);
        set_mode(Mode::Hang);
        let first = s.execute("ai.generate", json!({"kind": "picture", "prompt": "one"})).unwrap();
        let err = s.execute("ai.generate", json!({"kind": "picture", "prompt": "one"})).unwrap_err().to_string();
        assert!(err.contains("0 pictures"), "{err}");
        assert_eq!(filmcraft_ai::state(&mut s).budget.reserved.images, 1);
        // End the first one: once it was sent it stays charged.
        let job = first["job"].as_u64().unwrap();
        s.execute("ai.cancel", json!({"job": job})).unwrap();
        wait_job(&mut s, job);
        let b = &filmcraft_ai::state(&mut s).budget;
        assert_eq!((b.used_images, b.reserved.images), (1, 0));
        assert!(s.execute("ai.generate", json!({"kind": "picture", "prompt": "one"})).is_err());
    });
}

#[test]
fn cancel_imports_nothing_and_removes_partial_file() {
    with_ai_dir("cancel_imports_nothing_and_removes_partial_file", |dir| {
        let mut s = Session::default();
        setup(&mut s);
        let proj = save_project(&mut s, dir);
        let folder = proj.join("AI Generated");
        for mode in [Mode::Hang, Mode::FinishAfterCancel] {
            set_mode(mode);
            let r = req(Kind::Picture, "cancel me");
            let ledger = ledger_for(&mut s, &r);
            let submits = SUBMITS.load(Ordering::SeqCst);
            let job = generate::start(&mut s, r, Caller::Person, Some(ledger)).unwrap();
            let t0 = Instant::now();
            while SUBMITS.load(Ordering::SeqCst) == submits {
                assert!(t0.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(10));
            }
            s.execute("ai.cancel", json!({"job": job})).unwrap();
            let done = wait_job(&mut s, job);
            assert_eq!(done["state"], json!("cancelled"), "{done}");
            assert_eq!(done["items"], json!([]));
            assert!(ai_bin(&s).is_none_or(|b| bin_items(&s, b).is_empty()));
            assert!(files_in(&folder).is_empty(), "{:?}", files_in(&folder));
        }
        // A cancel that lands after the result was written to disk, before the import: the
        // written file is deleted and nothing is imported.
        set_mode(Mode::Picture);
        let r = req(Kind::Picture, "cancel me");
        let ledger = ledger_for(&mut s, &r);
        let job = generate::start(&mut s, r, Caller::Person, Some(ledger)).unwrap();
        let outputs = filmcraft_ai::state(&mut s).pending.iter().find(|p| p.job == job).unwrap().outputs.clone();
        let t0 = Instant::now();
        while outputs.lock().unwrap().is_none() {
            assert!(t0.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(files_in(&folder).len(), 1, "the result is on disk before the import");
        s.execute("ai.cancel", json!({"job": job})).unwrap();
        let done = wait_job(&mut s, job);
        assert_eq!((done["state"].as_str(), &done["items"]), (Some("cancelled"), &json!([])));
        assert!(ai_bin(&s).is_none_or(|b| bin_items(&s, b).is_empty()));
        assert!(files_in(&folder).is_empty(), "{:?}", files_in(&folder));
    });
}

#[test]
fn regenerate_reuses_sidecar_prompt() {
    with_ai_dir("regenerate_reuses_sidecar_prompt", |dir| {
        let mut s = Session::default();
        setup(&mut s);
        save_project(&mut s, dir);
        let r = GenerateRequest { aspect: "1:1".into(), ..req(Kind::Picture, "a teapot made of glass") };
        grant_saved(&mut s, &r);
        set_budget(&mut s, 3, 0);
        let v = s.execute("ai.generate", json!({"kind": "picture", "prompt": "a teapot made of glass", "aspect": "1:1", "wait": true})).unwrap();
        let first = v["items"][0].as_u64().unwrap();
        let v = s.execute("ai.regenerate", json!({"item": first, "variations": 2})).unwrap();
        let jobs: Vec<u64> = v["jobs"].as_array().unwrap().iter().map(|j| j.as_u64().unwrap()).collect();
        assert_eq!(jobs.len(), 2);
        for job in jobs {
            let done = wait_job(&mut s, job);
            let item = done["items"][0].as_u64().unwrap();
            let side = filmcraft_ai::sidecar::read_sidecar(&media_path(&s, item)).unwrap();
            assert_eq!((side.prompt.as_str(), side.aspect.as_str()), ("a teapot made of glass", "1:1"));
        }
        assert_eq!(filmcraft_ai::state(&mut s).budget.used_images, 3);
        assert_eq!(last_request().inputs.len(), 1);
    });
}

#[test]
fn clip_with_start_uses_animate_picture() {
    with_ai_dir("clip_with_start_uses_animate_picture", |dir| {
        let mut s = Session::default();
        setup(&mut s);
        save_project(&mut s, dir);
        let start = dir.join("start.png");
        std::fs::write(&start, png()).unwrap();
        let r = GenerateRequest { start: Some(start.clone()), seconds: Some(6), ..req(Kind::Clip, "the fox runs") };
        let view = generate::plan(&mut s, &r).unwrap();
        assert_eq!((view.tool.as_str(), view.model.as_str()), ("animate-picture", "fake-model"));
        assert_eq!(view.work, filmcraft_ai::Work { images: 0, video_seconds: 6 });
        assert_eq!(generate::plan(&mut s, &req(Kind::Clip, "x")).unwrap().tool, "generate-video");
        assert_eq!(generate::plan(&mut s, &req(Kind::Picture, "x")).unwrap().tool, "generate-image");
        let v = s.execute("ai.plan", json!({"kind": "clip", "prompt": "the fox runs", "start": start.to_string_lossy(), "seconds": 6})).unwrap();
        assert_eq!(v["tool"], json!("animate-picture"));
        assert_eq!(v["needsConsent"], json!(true));
        assert_eq!(SUBMITS.load(Ordering::SeqCst), 0, "planning sends nothing");

        let ledger = ledger_for(&mut s, &r);
        let job = generate::start(&mut s, r, Caller::Person, Some(ledger)).unwrap();
        let done = wait_job(&mut s, job);
        let sent = last_request();
        assert_eq!(sent.capability.as_str(), "video.generate");
        assert_eq!(sent.count(&InputRole::Source), 1);
        assert!(
            matches!(&sent.inputs.iter().find(|i| i.role == InputRole::Source).unwrap().payload, Payload::Inline { media_type, .. } if media_type.as_str() == "image/png")
        );
        assert_eq!(sent.params.get("seconds"), Some(&json!(6)));
        assert_eq!(sent.params.get("aspect"), Some(&json!("9:16")));
        let item = done["items"][0].as_u64().unwrap();
        let side = filmcraft_ai::sidecar::read_sidecar(&media_path(&s, item)).unwrap();
        assert_eq!(side.tool, "animate-picture");
        assert_eq!(side.start.as_deref(), Some(start.as_path()));
        assert_eq!(side.seconds, Some(6));
    });
}

#[test]
fn open_generate_takes_a_prefill() {
    with_ai_dir("open_generate_takes_a_prefill", |dir| {
        let mut s = Session::default();
        let picture = dir.join("fox.png");
        std::fs::write(&picture, png()).unwrap();
        let v = s.execute("file.import", json!({"paths": [picture.to_string_lossy()]})).unwrap();
        let item = s.project.items.keys().copied().max().map(|i| i.0).unwrap_or_else(|| panic!("imported: {v}"));
        // no sidecar: refused, and nothing is opened
        assert!(s.execute("ai.openGenerate", json!({"item": item})).is_err());
        assert_eq!(filmcraft_ai::state(&mut s).open_generate, None);
        let side = filmcraft_ai::Sidecar {
            version: 1,
            tool: "generate-image".into(),
            service: "Fake AI".into(),
            model: "fake-model".into(),
            prompt: "a fox".into(),
            start: None,
            end: None,
            aspect: "1:1".into(),
            seconds: None,
            created: 0,
        };
        filmcraft_ai::sidecar::write_sidecar(&picture, &side).unwrap();
        s.execute("ai.openGenerate", json!({"item": item, "variations": 4})).unwrap();
        let open = filmcraft_ai::state(&mut s).open_generate.clone().unwrap();
        assert_eq!(open, filmcraft_ai::OpenGenerate { bin: None, item: Some(item), variations: 4, start: None });
        let r = filmcraft_ai::request_for_item(&s, item).unwrap();
        assert_eq!((r.kind, r.prompt.as_str(), r.aspect.as_str(), r.regenerate_of), (Kind::Picture, "a fox", "1:1", Some(item)));
        assert!(s.execute("ai.openGenerate", json!({"item": item, "variations": 5})).is_err());
        s.execute("ai.openGenerate", json!({"start": picture.to_string_lossy(), "bin": 7})).unwrap();
        let open = filmcraft_ai::state(&mut s).open_generate.clone().unwrap();
        assert_eq!(open, filmcraft_ai::OpenGenerate { bin: Some(7), item: None, variations: 1, start: Some(picture) });
    });
}
