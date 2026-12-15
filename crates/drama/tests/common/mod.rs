//! Shared by the drama tests that use AI: a child process per test with its own `CRAFT_AI_DIR`
//! (see filmcraft-ai's tests), and a fake service that answers `text.complete` with scripted
//! replies picked by the prompt's kind and `image.generate` with a small PNG.
#![allow(dead_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use craft_ai_client::ProviderFactory;
use craft_ai_core::{
    AiError, AppId, Binding, CapabilityId, CapabilitySpec, ConnectionId, Event, InputRole, JobId, JobSnapshot, JobState, ModelId, ModelInfo, Output, Payload,
    Provider, Request, RoleId,
};
use craft_ai_native::ConsentFile;
use craft_ai_native::shared::SharedStore;
use filmcraft_engine::Session;
use serde_json::json;

static ENV: Mutex<()> = Mutex::new(());
const CHILD: &str = "FILMCRAFT_DRAMA_TEST_CHILD";

/// Runs `body` in a child process with `CRAFT_AI_DIR` set to a fresh temp folder.
pub fn with_ai_dir(name: &str, body: impl FnOnce(&Path)) {
    if std::env::var_os(CHILD).is_some() {
        let dir = std::env::var_os("CRAFT_AI_DIR").filter(|d| !d.is_empty()).map(PathBuf::from);
        let dir = dir.expect("CRAFT_AI_DIR must be set in the child");
        filmcraft_ai::set_data_dir_for_tests(dir.join("data"));
        filmcraft_ai::set_factory_for_tests(fake_factory);
        filmcraft_ai::install();
        filmcraft_drama::install();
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

/// Scripted replies per prompt kind (`story`, `episodes`, `cast`, `shots`, `camera`, `acting`):
/// each call takes the first; the last one stays for later calls.
static REPLIES: Mutex<Option<HashMap<&'static str, Vec<String>>>> = Mutex::new(None);
/// Every prompt sent, in order.
pub static PROMPTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
pub static TEXT_SUBMITS: AtomicUsize = AtomicUsize::new(0);
/// While set, every job stays running.
pub static HOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub static IMAGE_SUBMITS: AtomicUsize = AtomicUsize::new(0);

pub fn script(kind: &'static str, replies: &[&str]) {
    let mut g = REPLIES.lock().unwrap_or_else(PoisonError::into_inner);
    g.get_or_insert_with(HashMap::new).insert(kind, replies.iter().map(|r| (*r).to_owned()).collect());
}

pub fn prompts() -> Vec<String> {
    PROMPTS.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Which template a prompt came from, by a phrase only that template has.
fn kind_of(prompt: &str) -> &'static str {
    for (phrase, kind) in [
        ("story editor", "story"),
        ("split a drama story into episodes", "episodes"),
        ("casting a vertical drama", "cast"),
        ("Plan the shots", "shots"),
        ("cinematographer", "camera"),
        ("acting coach", "acting"),
    ] {
        if prompt.contains(phrase) {
            return kind;
        }
    }
    "unknown"
}

fn next_reply(kind: &str) -> String {
    let mut g = REPLIES.lock().unwrap_or_else(PoisonError::into_inner);
    let list = g.get_or_insert_with(HashMap::new).get_mut(kind);
    match list {
        Some(l) if l.len() > 1 => l.remove(0),
        Some(l) if l.len() == 1 => l[0].clone(),
        _ => format!("no scripted reply for {kind}"),
    }
}

struct Fake {
    /// job id → reply events
    jobs: Mutex<HashMap<String, Vec<Event>>>,
}

pub fn png() -> Vec<u8> {
    filmcraft_testkit::golden::encode_png(&filmcraft_testkit::golden::Rgba8::new(16, 16, vec![120; 16 * 16 * 4])).unwrap()
}

impl Provider for Fake {
    fn models(&self) -> Result<Vec<ModelInfo>, AiError> {
        Ok(vec![model()])
    }
    fn submit(&self, _: &ModelId, request: &Request) -> Result<JobId, AiError> {
        let prompt = request
            .inputs
            .iter()
            .find_map(|i| match (&i.role, &i.payload) {
                (InputRole::Prompt, Payload::Text { text }) => Some(text.clone()),
                _ => None,
            })
            .unwrap_or_default();
        let events = if request.capability.as_str() == "text.complete" {
            TEXT_SUBMITS.fetch_add(1, Ordering::SeqCst);
            PROMPTS.lock().unwrap_or_else(PoisonError::into_inner).push(prompt.clone());
            vec![Event::TextDelta { text: next_reply(kind_of(&prompt)) }]
        } else {
            IMAGE_SUBMITS.fetch_add(1, Ordering::SeqCst);
            vec![Event::Output(Output { payload: Payload::inline("image/png", png()).unwrap(), label: None })]
        };
        let id = format!("fake-{}", TEXT_SUBMITS.load(Ordering::SeqCst) * 1000 + IMAGE_SUBMITS.load(Ordering::SeqCst));
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner).insert(id.clone(), events);
        JobId::new(&id).map_err(|e| AiError::invalid(e.to_string()))
    }
    fn poll(&self, job: &JobId) -> Result<JobSnapshot, AiError> {
        if HOLD.load(Ordering::SeqCst) {
            return Ok(JobSnapshot::new(JobState::Running { percent: None }));
        }
        let mut snap = JobSnapshot::new(JobState::Succeeded);
        snap.events = self.jobs.lock().unwrap_or_else(PoisonError::into_inner).get(job.as_str()).cloned().unwrap_or_default();
        Ok(snap)
    }
    fn cancel(&self, _: &JobId) -> Result<(), AiError> {
        Ok(())
    }
}

fn fake_factory() -> ProviderFactory {
    let mut f = filmcraft_ai::factory();
    f.register("fakeai", |_, _| Ok(Arc::new(Fake { jobs: Mutex::new(HashMap::new()) }) as Arc<dyn Provider>));
    f
}

fn model() -> ModelInfo {
    ModelInfo::new(ModelId::new("fake-model").unwrap(), "Fake model")
        .with(CapabilitySpec::new(CapabilityId::parse("text.complete").unwrap()).accepting(InputRole::Prompt, 1).requiring(InputRole::Prompt))
        .with(CapabilitySpec::new(CapabilityId::parse("image.generate").unwrap()).accepting(InputRole::Prompt, 1).requiring(InputRole::Prompt))
}

/// Binds every FilmCraft tool to a remote fake connection and saves the person's OK for Write and
/// Generate image, so agents may use both.
pub fn setup_ai(s: &mut Session) {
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
            for tool in [filmcraft_ai::WRITE, "generate-image"] {
                store.defaults.push(Binding {
                    role: RoleId::new(tool).unwrap(),
                    connection: ConnectionId::new("fake").unwrap(),
                    model: ModelId::new("fake-model").unwrap(),
                });
            }
        })
        .unwrap();
    let file = ConsentFile::at_default_location(&AppId::new("filmcraft").unwrap()).unwrap();
    let mut ledger = file.load_or_empty();
    ledger.grant(&filmcraft_ai::write::plan(s, "anything").unwrap().disclosure);
    let pic = filmcraft_ai::generate::GenerateRequest {
        kind: filmcraft_ai::Kind::Picture,
        prompt: "anything".into(),
        start: None,
        end: None,
        aspect: "9:16".into(),
        seconds: None,
        bin: None,
        regenerate_of: None,
        dir: None,
    };
    ledger.grant(&filmcraft_ai::generate::plan(s, &pic).unwrap().disclosure);
    file.save(&ledger).unwrap();
}

/// A saved project `<dir>/<name>.fcproj` and a new series on it; the project file's path.
pub fn project_with_series(s: &mut Session, dir: &Path, name: &str, title: &str) -> PathBuf {
    let path = dir.join(format!("{name}.fcproj"));
    s.execute("file.saveAs", json!({"path": path.to_string_lossy()})).unwrap();
    s.execute("drama.new", json!({"title": title})).unwrap();
    path
}

/// Polls until no stage job of the open series' session is running.
pub fn settle(s: &mut Session) {
    let t0 = Instant::now();
    loop {
        s.poll_persistence();
        if filmcraft_drama::state(s).pending.is_empty() {
            return;
        }
        assert!(t0.elapsed() < Duration::from_secs(30), "stage jobs did not end");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Approves stages as the person, after marking them ready (tests skip running them).
pub fn approve_through(s: &mut Session, last: filmcraft_drama::model::Stage) {
    use filmcraft_drama::model::{Stage, Status};
    for st in Stage::ALL {
        let series = filmcraft_drama::state(s).series.as_mut().unwrap();
        if series.stage(st) != Status::Approved {
            series.set_stage(st, Status::Ready, "");
            filmcraft_drama::approve(s, st, filmcraft_ai::Caller::Person).unwrap();
        }
        if st == last {
            return;
        }
    }
}

/// Sets the agent budget's limits (the file every process shares, and the session's copy).
pub fn set_budget(s: &mut Session, images: u32, seconds: u32) {
    let (b, ()) = filmcraft_ai::Budget::update(&filmcraft_ai::budget_path(), |b| {
        b.images = images;
        b.video_seconds = seconds;
    })
    .unwrap();
    filmcraft_ai::state(s).budget = b;
}

/// Two characters (Mia with two outfits, Leo with one) and one location, Cast approved.
pub fn cast_two(s: &mut Session) {
    use filmcraft_drama::model::{Character, Location, Outfit, Stage};
    let series = filmcraft_drama::state(s).series.as_mut().unwrap();
    let outfit = |n: &str| Outfit { name: n.into(), look: format!("{n} clothes"), ..Outfit::default() };
    series.style = "warm film look".into();
    series.characters = vec![
        Character {
            id: "mia".into(),
            name: "Mia".into(),
            fixed_look: "dark bob".into(),
            outfits: vec![outfit("office"), outfit("wedding")],
            ..Character::default()
        },
        Character { id: "leo".into(), name: "Leo".into(), fixed_look: "beard".into(), outfits: vec![outfit("suit")], ..Character::default() },
    ];
    series.locations = vec![Location { id: "lobby".into(), name: "Lobby".into(), description: "marble".into(), ..Location::default() }];
    approve_through(s, Stage::Cast);
}
