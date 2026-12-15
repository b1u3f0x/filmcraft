//! The Write tool: text jobs, consent for agents, no budget. A fake `text.complete` service stands
//! in for every AI service; each test runs in a child process with its own `CRAFT_AI_DIR` (see
//! `generate.rs`).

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
use filmcraft_ai::{Caller, budget_path, write};
use filmcraft_engine::Session;
use serde_json::json;

static ENV: Mutex<()> = Mutex::new(());
const CHILD: &str = "FILMCRAFT_AI_TEST_CHILD";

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

/// What the fake answers: text pieces, or one JSON output.
static REPLY: Mutex<Vec<Event>> = Mutex::new(Vec::new());
static SUBMITS: AtomicUsize = AtomicUsize::new(0);

fn reply(events: Vec<Event>) {
    *REPLY.lock().unwrap_or_else(PoisonError::into_inner) = events;
}

struct Fake;

impl Provider for Fake {
    fn models(&self) -> Result<Vec<ModelInfo>, AiError> {
        Ok(vec![model()])
    }
    fn submit(&self, _: &ModelId, _: &Request) -> Result<JobId, AiError> {
        SUBMITS.fetch_add(1, Ordering::SeqCst);
        JobId::new("fake-1").map_err(|e| AiError::invalid(e.to_string()))
    }
    fn poll(&self, _: &JobId) -> Result<JobSnapshot, AiError> {
        let mut snap = JobSnapshot::new(JobState::Succeeded);
        snap.events = REPLY.lock().unwrap_or_else(PoisonError::into_inner).clone();
        Ok(snap)
    }
    fn cancel(&self, _: &JobId) -> Result<(), AiError> {
        Ok(())
    }
}

fn fake_factory() -> ProviderFactory {
    let mut f = filmcraft_ai::factory();
    f.register("fakeai", |_, _| Ok(Arc::new(Fake) as Arc<dyn Provider>));
    f
}

fn model() -> ModelInfo {
    ModelInfo::new(ModelId::new("fake-model").unwrap(), "Fake model")
        .with(CapabilitySpec::new(CapabilityId::parse("text.complete").unwrap()).accepting(InputRole::Prompt, 1).requiring(InputRole::Prompt))
}

/// Builds the AI state (which declares FilmCraft's own tools), then binds every tool to a remote
/// fake connection.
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
            store.defaults.push(Binding {
                role: RoleId::new(filmcraft_ai::WRITE).unwrap(),
                connection: ConnectionId::new("fake").unwrap(),
                model: ModelId::new("fake-model").unwrap(),
            });
        })
        .unwrap();
}

fn grant_saved(s: &mut Session) {
    let plan = write::plan(s, "anything").unwrap();
    let file = ConsentFile::at_default_location(&AppId::new("filmcraft").unwrap()).unwrap();
    let mut ledger = file.load_or_empty();
    ledger.grant(&plan.disclosure);
    file.save(&ledger).unwrap();
}

fn wait_text(s: &mut Session, job: u64) -> Result<String, String> {
    let t0 = Instant::now();
    loop {
        s.poll_persistence();
        if let Some(r) = write::take(s, job) {
            return r;
        }
        assert!(t0.elapsed() < Duration::from_secs(30), "write job {job} did not end");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn write_returns_the_text_in_order() {
    with_ai_dir("write_returns_the_text_in_order", |_| {
        let mut s = Session::default();
        setup(&mut s);
        grant_saved(&mut s);
        reply(vec![Event::TextDelta { text: "Hel".into() }, Event::TextDelta { text: "lo".into() }]);
        let job = write::start(&mut s, "Say hello".into(), Caller::Agent, None).unwrap();
        assert_eq!(wait_text(&mut s, job), Ok("Hello".to_owned()));
        assert_eq!(write::take(&mut s, job), None, "a result is taken once");
    });
}

#[test]
fn an_agent_without_consent_is_refused_and_nothing_is_sent() {
    with_ai_dir("an_agent_without_consent_is_refused_and_nothing_is_sent", |_| {
        let mut s = Session::default();
        setup(&mut s);
        let err = write::start(&mut s, "Say hello".into(), Caller::Agent, None).unwrap_err();
        assert!(err.contains("needs your OK"), "{err}");
        assert_eq!(SUBMITS.load(Ordering::SeqCst), 0);
    });
}

#[test]
fn write_charges_no_budget() {
    with_ai_dir("write_charges_no_budget", |_| {
        let mut s = Session::default();
        setup(&mut s);
        grant_saved(&mut s);
        let before = std::fs::read(budget_path()).ok();
        reply(vec![Event::TextDelta { text: "ok".into() }]);
        let job = write::start(&mut s, "Say ok".into(), Caller::Agent, None).unwrap();
        assert_eq!(wait_text(&mut s, job), Ok("ok".to_owned()));
        assert_eq!(std::fs::read(budget_path()).ok(), before, "the budget file is untouched");
    });
}

#[test]
fn a_json_output_is_returned_as_its_text() {
    with_ai_dir("a_json_output_is_returned_as_its_text", |_| {
        let mut s = Session::default();
        setup(&mut s);
        grant_saved(&mut s);
        let json = br#"{"title":"T"}"#.to_vec();
        reply(vec![Event::Output(Output { payload: Payload::inline("application/json", json).unwrap(), label: None })]);
        let job = write::start(&mut s, "JSON please".into(), Caller::Agent, None).unwrap();
        assert_eq!(wait_text(&mut s, job), Ok(r#"{"title":"T"}"#.to_owned()));
    });
}

#[test]
fn status_lists_four_tools() {
    with_ai_dir("status_lists_four_tools", |_| {
        let mut s = Session::default();
        let v = s.execute("ai.status", json!({})).unwrap();
        let ids: Vec<&str> = v["tools"].as_array().unwrap().iter().map(|t| t["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["generate-image", "generate-video", "animate-picture", "write"]);
        let w = &v["tools"][3];
        assert_eq!(w["ready"], json!(false), "{w}");
        assert!(w.to_string().contains("no model is chosen"), "{w}");
    });
}
