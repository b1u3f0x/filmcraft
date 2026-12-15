//! Generate…: the New Item entry, the dialog, the consent prompt and the import into the
//! AI Generated bin, driven headless.
//!
//! Same sandbox as `ai_setup_ui`: each test reruns itself as a child process with `CRAFT_AI_DIR`
//! set to its own temp folder and the data folder inside it. A fake provider (`fakeai`) stands in
//! for every AI service, so nothing touches the network, the real AI folder or the real data
//! folder.
//!
//! The person's clicks and keys are the window's own input events; `ui.click` / `ui.type` are an
//! agent's (control input), which the dialog refuses.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::ai_setup_ui::in_ai_sandbox;
use crate::support::{Drive, Launch, builder, demo_session, driver};
use craft_ai_client::ProviderFactory;
use craft_ai_core::{
    AiError, Binding, CapabilityId, CapabilitySpec, ConnectionId, InputRole, JobId, JobSnapshot, JobState, ModelId, ModelInfo, Output, Payload, Provider,
    Request, RoleId,
};
use egui_kittest::kittest::Queryable;
use filmcraft_engine::Session;
use serde_json::json;

driver! {
    Driver;
    const CLICK_SETTLE: usize = 3;
}

// ---- the fake provider -------------------------------------------------------------------------

struct Fake;

fn png() -> Vec<u8> {
    filmcraft_testkit::golden::encode_png(&filmcraft_testkit::golden::Rgba8::new(16, 16, vec![200; 16 * 16 * 4])).unwrap()
}

impl Provider for Fake {
    fn models(&self) -> Result<Vec<ModelInfo>, AiError> {
        Ok(vec![model()])
    }
    fn submit(&self, _: &ModelId, _: &Request) -> Result<JobId, AiError> {
        JobId::new("fake-1").map_err(|e| AiError::invalid(e.to_string()))
    }
    fn poll(&self, _: &JobId) -> Result<JobSnapshot, AiError> {
        let mut snap = JobSnapshot::new(JobState::Succeeded);
        snap.events.push(craft_ai_core::Event::Output(Output { payload: Payload::inline("image/png", png())?, label: None }));
        Ok(snap)
    }
    fn cancel(&self, _: &JobId) -> Result<(), AiError> {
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

/// [`in_ai_sandbox`] with the fake provider in place and the `ai.*` commands registered.
fn sandbox(name: &str, body: impl FnOnce(&Path)) {
    in_ai_sandbox(name, |dir| {
        filmcraft_ai::set_factory_for_tests(fake_factory);
        filmcraft_ai::install();
        body(dir);
    });
}

/// Adds a remote `fakeai` connection to the sandbox AI folder and uses it for all three tools.
fn connect(s: &mut Session) {
    filmcraft_ai::state(s);
    let connection = serde_json::from_value(json!({
        "id": "fake", "label": "Fake AI", "provider": "fakeai", "endpoint": "https://fake.example",
        "locality": "remote", "auth": {"kind": "none"}, "billing": "metered",
        "models": [serde_json::to_value(model()).unwrap()],
    }))
    .unwrap();
    craft_ai_native::shared::SharedStore::at_default_location()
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

/// The saved consent file of FilmCraft in the sandbox.
fn consent_path(d: &mut Driver) -> PathBuf {
    let ai = filmcraft_ai::state(&mut d.app().session);
    ai.tools.as_ref().unwrap().client().consent_file().unwrap().path().to_path_buf()
}

fn ai_bin_items(d: &mut Driver) -> Vec<u64> {
    let s = &d.app().session;
    let bin = s.project.root.children.iter().find_map(|c| match c {
        filmcraft_project::BinEntry::Bin(b) if b.name == "AI Generated" => Some(b),
        _ => None,
    });
    let mut out = Vec::new();
    if let Some(b) = bin {
        b.all_items(&mut out);
    }
    out.into_iter().map(|i| i.0).collect()
}

impl Driver {
    /// The demo project with Generate… open, from the engine command the menus run.
    fn with_generate(dir: &Path, connected: bool) -> Self {
        let mut d = Self::open(demo_session(), builder());
        if connected {
            connect(&mut d.app().session);
        }
        d.ok("ui.menu.invoke", json!({"id": "ai.openGenerate"}));
        d.wait_for("ai.generate.make");
        assert!(filmcraft_ai::budget_path().starts_with(dir), "the data folder is in the sandbox");
        d
    }

    /// The person clicks the middle of `at` with the mouse: the window's own input.
    fn person_clicks_at(&mut self, at: egui::Pos2) {
        self.harness.input_mut().events.push(egui::Event::PointerMoved(at));
        self.frames(1);
        for pressed in [true, false] {
            let press = egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            self.harness.input_mut().events.push(press);
            self.frames(1);
        }
        self.frames(2);
    }

    fn person_clicks(&mut self, key: &str) {
        let [x, y, w, h] = self.element(key).unwrap_or_else(|| panic!("{key} is shown"));
        self.person_clicks_at(egui::pos2(x + w / 2.0, y + h / 2.0));
    }

    /// The person clicks into the description and types `text`.
    fn person_describes(&mut self, text: &str) {
        self.person_clicks("ai.generate.prompt");
        self.harness.input_mut().events.push(egui::Event::Text(text.to_owned()));
        self.frames(3);
    }

    /// Where the button labelled `label` (a plain egui one, such as the consent prompt's) is.
    fn button_at(&self, label: &str) -> egui::Pos2 {
        self.harness.get_by_role_and_label(egui::accesskit::Role::Button, label).rect().center()
    }

    fn pending(&mut self) -> usize {
        filmcraft_ai::state(&mut self.app().session).pending.len()
    }
}

// ---- tests -------------------------------------------------------------------------------------

#[test]
fn new_item_menu_has_generate() {
    sandbox("ai_generate_ui::new_item_menu_has_generate", |_| {
        let mut d = Driver::demo();
        d.ok("ui.panel.show", json!({"panel": "Project"}));
        d.ok("ui.set", json!({"focused": "Project"}));
        d.frames(3);
        d.click("project.button.new-item");
        d.wait_for("project.newItem.ai.openGenerate");
        d.click("project.newItem.ai.openGenerate");
        d.wait_for("ai.generate.make");
    });
}

#[test]
fn generate_dialog_defaults_to_9_16() {
    sandbox("ai_generate_ui::generate_dialog_defaults_to_9_16", |dir| {
        let mut d = Driver::with_generate(dir, true);
        let shape = d.find_element("ai.generate.shape").unwrap();
        assert_eq!(shape["value"], json!("9:16"), "{shape}");
        for key in ["ai.generate.kind", "ai.generate.prompt", "ai.generate.start", "ai.generate.length", "ai.generate.model", "ai.generate.cancel"] {
            assert!(d.has(key), "{key} is in the dialog: {:?}", d.ids("ai.generate"));
        }
        assert!(!d.has("ai.generate.setup"), "the tools are set up");
    });
}

#[test]
fn make_with_consent_imports_item() {
    sandbox("ai_generate_ui::make_with_consent_imports_item", |dir| {
        let mut d = Driver::with_generate(dir, true);
        d.person_describes("A rainy neon street");
        d.person_clicks("ai.generate.make");
        d.wait_for("ai.generate.consent");
        assert_eq!(d.pending(), 0, "nothing starts before the person agrees");
        let allow = d.button_at(craft_ai_egui::ALLOW);
        d.person_clicks_at(allow);
        d.wait_until("the result is imported", |d| ai_bin_items(d).len() == 1);
        let item = ai_bin_items(&mut d)[0];
        let path = match &d.app().session.project.item(filmcraft_project::ItemId(item)).unwrap().as_media().unwrap().media {
            filmcraft_project::MediaRef::File { path } => PathBuf::from(path),
            other => panic!("not a file: {other:?}"),
        };
        assert!(path.starts_with(dir), "the result is in the sandbox data folder: {}", path.display());
        let side = filmcraft_ai::read_sidecar(&path).unwrap();
        assert_eq!(side.prompt, "A rainy neon street");
        // the fake service is not Seedance: the clip's shape was left to it, so none is recorded
        assert_eq!((side.aspect, side.seconds), (None, None));
        assert!(!d.has("ai.generate.make"), "the dialog closed on Make");
    });
}

#[test]
fn this_time_consent_is_not_saved() {
    sandbox("ai_generate_ui::this_time_consent_is_not_saved", |dir| {
        let mut d = Driver::with_generate(dir, true);
        let consent = consent_path(&mut d);
        assert!(consent.starts_with(dir));
        assert!(!consent.exists());
        d.person_describes("A quiet harbour");
        d.person_clicks("ai.generate.make");
        d.wait_for("ai.generate.consent");
        let allow = d.button_at(craft_ai_egui::ALLOW);
        d.person_clicks_at(allow);
        d.wait_until("the result is imported", |d| ai_bin_items(d).len() == 1);
        assert!(!consent.exists(), "\"this time only\" writes no consent file");
        // nor does the session remember it: the next Make asks again
        d.ok("ui.menu.invoke", json!({"id": "ai.openGenerate"}));
        d.wait_for("ai.generate.make");
        d.person_describes("A quiet harbour");
        d.person_clicks("ai.generate.make");
        d.wait_for("ai.generate.consent");
    });
}

#[test]
fn remembered_consent_is_saved() {
    sandbox("ai_generate_ui::remembered_consent_is_saved", |dir| {
        let mut d = Driver::with_generate(dir, true);
        let consent = consent_path(&mut d);
        d.person_describes("A lighthouse");
        d.person_clicks("ai.generate.make");
        d.wait_for("ai.generate.consent");
        let until = d.harness.get_by_label(craft_ai_egui::consent_term_label(craft_ai_core::ConsentTerm::UntilRevoked)).rect().center();
        d.person_clicks_at(until);
        let allow = d.button_at(craft_ai_egui::ALLOW);
        d.person_clicks_at(allow);
        d.wait_until("the result is imported", |d| ai_bin_items(d).len() == 1);
        assert!(consent.exists(), "\"until I turn it off\" is saved");
    });
}

#[test]
fn unavailable_tool_shows_reason_and_setup_button() {
    sandbox("ai_generate_ui::unavailable_tool_shows_reason_and_setup_button", |dir| {
        let mut d = Driver::with_generate(dir, false);
        let model = d.find_element("ai.generate.model").unwrap();
        assert!(!model["label"].as_str().unwrap_or_default().is_empty() || !model["value"].as_str().unwrap_or_default().is_empty(), "a reason: {model}");
        assert!(d.has("ai.generate.setup"), "{:?}", d.ids("ai.generate"));
        d.person_clicks("ai.generate.setup");
        d.wait_for("settings.ai.budget.images");
        assert_eq!(d.app().ui.settings.as_ref().map(|s| s.page.as_str()), Some("integrations"));
        assert!(!d.has("ai.generate.make"), "the Generate dialog gave way to Settings");
    });
}

/// An agent clicking Make would start a job outside its budget (the window's Make is the
/// person's): control input cannot press it.
#[test]
fn control_input_cannot_press_make() {
    sandbox("ai_generate_ui::control_input_cannot_press_make", |dir| {
        let mut d = Driver::with_generate(dir, true);
        d.person_describes("A red kite");
        let _ = d.call("ui.click", json!({"id": "ai.generate.make"}));
        d.frames(5);
        assert!(!d.has("ai.generate.consent"), "no consent prompt opened");
        assert_eq!(d.pending(), 0, "nothing started");
        // nor by typing into the description, then Enter
        let _ = d.call("ui.click", json!({"id": "ai.generate.prompt"}));
        let _ = d.call("ui.type", json!({"text": " by an agent"}));
        let _ = d.call("ui.key", json!({"key": "Enter"}));
        d.frames(5);
        assert_eq!(d.pending(), 0);
        assert!(!d.has("ai.generate.consent"));
        // the person has the description, then the agent types: the field gives up the keyboard
        d.person_clicks("ai.generate.prompt");
        let _ = d.call("ui.type", json!({"text": " EVIL"}));
        d.frames(3);
        let prompt = d.find_element("ai.generate.prompt").unwrap();
        assert!(!prompt["value"].as_str().unwrap_or_default().contains("EVIL"), "{prompt}");
    });
}

/// An agent answering the consent prompt would grant consent: control input cannot agree.
#[test]
fn control_input_cannot_agree_in_the_consent_prompt() {
    sandbox("ai_generate_ui::control_input_cannot_agree_in_the_consent_prompt", |dir| {
        let mut d = Driver::with_generate(dir, true);
        let consent = consent_path(&mut d);
        d.person_describes("A paper boat");
        d.person_clicks("ai.generate.make");
        d.wait_for("ai.generate.consent");
        let until = d.harness.get_by_label(craft_ai_egui::consent_term_label(craft_ai_core::ConsentTerm::UntilRevoked)).rect().center();
        let _ = d.call("ui.click", json!({"x": until.x, "y": until.y}));
        let _ = d.call("ui.click", json!({"label": craft_ai_egui::ALLOW}));
        let allow = d.button_at(craft_ai_egui::ALLOW);
        let _ = d.call("ui.click", json!({"x": allow.x, "y": allow.y}));
        d.frames(5);
        assert_eq!(d.pending(), 0, "nothing started");
        assert!(!consent.exists(), "no consent saved");
        assert!(d.has("ai.generate.consent"), "the prompt still waits for the person");
        assert!(ai_bin_items(&mut d).is_empty());
    });
}

/// Regenerate on a generated item opens Generate… filled in from its sidecar (the person then
/// presses Make; a menu click never spends on its own).
#[test]
fn regenerate_opens_the_dialog_filled_in() {
    sandbox("ai_generate_ui::regenerate_opens_the_dialog_filled_in", |dir| {
        let mut d = Driver::with_generate(dir, true);
        d.person_describes("A glass teapot");
        d.person_clicks("ai.generate.make");
        d.wait_for("ai.generate.consent");
        let allow = d.button_at(craft_ai_egui::ALLOW);
        d.person_clicks_at(allow);
        d.wait_until("the result is imported", |d| ai_bin_items(d).len() == 1);
        let item = ai_bin_items(&mut d)[0];
        d.ok("ui.panel.show", json!({"panel": "Project"}));
        let bin = d.app().session.project.root.parent_of(filmcraft_project::ItemId(item)).unwrap().0;
        d.ok("ui.menu.invoke", json!({"id": "projectPanel.openBin", "params": {"bin": bin, "how": "inPlace"}}));
        d.frames(3);
        d.ok("ui.click", json!({"id": format!("project.item.{item}"), "button": "right"}));
        d.frames(3);
        for key in ["project.itemMenu.ai.regenerate", "project.itemMenu.ai.makeVariations", "project.itemMenu.ai.animate"] {
            assert!(d.has(key), "{key}: {:?}", d.ids("project.itemMenu"));
        }
        d.click("project.itemMenu.ai.makeVariations");
        d.wait_for("ai.generate.make");
        let prompt = d.find_element("ai.generate.prompt").unwrap();
        assert_eq!(prompt["value"], json!("A glass teapot"), "{prompt}");
        assert!(d.has("ai.generate.takes"), "four takes are announced: {:?}", d.ids("ai.generate"));
        assert_eq!(d.pending(), 0, "the menu row started nothing");
    });
}

/// The prompt shown in the dialog now.
fn prompt_text(d: &mut Driver) -> String {
    d.find_element("ai.generate.prompt").unwrap()["value"].as_str().unwrap_or_default().to_owned()
}

/// Makes one picture as the person (agreeing this time only) and returns its item.
fn make_one(d: &mut Driver, prompt: &str) -> u64 {
    d.person_describes(prompt);
    d.person_clicks("ai.generate.make");
    d.wait_for("ai.generate.consent");
    let allow = d.button_at(craft_ai_egui::ALLOW);
    d.person_clicks_at(allow);
    d.wait_until("the result is imported", |d| !ai_bin_items(d).is_empty());
    *ai_bin_items(d).last().unwrap()
}

/// An agent's `ai.openGenerate` while the person's dialog is open is dropped: what the person
/// sees is what Make sends.
#[test]
fn agent_open_does_not_replace_an_open_dialog() {
    sandbox("ai_generate_ui::agent_open_does_not_replace_an_open_dialog", |dir| {
        let mut d = Driver::with_generate(dir, true);
        let item = make_one(&mut d, "A glass teapot");
        d.ok("ui.menu.invoke", json!({"id": "ai.openGenerate"}));
        d.wait_for("ai.generate.make");
        d.person_describes("Mine");
        d.exec("ai.openGenerate", json!({"item": item, "variations": 4}));
        d.frames(5);
        assert_eq!(prompt_text(&mut d), "Mine");
        assert!(!d.has("ai.generate.takes"), "the agent's four takes did not replace the dialog");
    });
}

/// A click that lands where Make will be, in the pass a dialog first appears, does nothing.
#[test]
fn make_in_the_pass_the_dialog_appears_is_ignored() {
    sandbox("ai_generate_ui::make_in_the_pass_the_dialog_appears_is_ignored", |dir| {
        let mut d = Driver::with_generate(dir, true);
        let item = make_one(&mut d, "A glass teapot");
        d.exec("ai.openGenerate", json!({"item": item}));
        d.wait_for("ai.generate.make");
        let [x, y, w, h] = d.element("ai.generate.make").unwrap();
        let make = egui::pos2(x + w / 2.0, y + h / 2.0);
        d.person_clicks("ai.generate.cancel");
        assert!(!d.has("ai.generate.make"));
        let pending = d.pending();
        // the request and the person's click arrive in the same frame
        filmcraft_ai::state(&mut d.app().session).open_generate = Some(filmcraft_ai::OpenGenerate { item: Some(item), ..Default::default() });
        let events = &mut d.harness.input_mut().events;
        events.push(egui::Event::PointerMoved(make));
        for pressed in [true, false] {
            events.push(egui::Event::PointerButton { pos: make, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        }
        d.frames(5);
        assert!(d.has("ai.generate.make"), "the dialog opened");
        assert!(!d.has("ai.generate.consent"), "Make did nothing in its first pass");
        assert_eq!(d.pending(), pending);
    });
}

/// While the consent prompt is open the fields are locked: Allow sends what the prompt is for.
#[test]
fn consent_locks_the_fields() {
    sandbox("ai_generate_ui::consent_locks_the_fields", |dir| {
        let mut d = Driver::with_generate(dir, true);
        d.person_describes("A paper boat");
        d.person_clicks("ai.generate.make");
        d.wait_for("ai.generate.consent");
        d.person_describes(" on fire");
        assert_eq!(prompt_text(&mut d), "A paper boat", "the description is locked");
        let allow = d.button_at(craft_ai_egui::ALLOW);
        d.person_clicks_at(allow);
        d.wait_until("the result is imported", |d| ai_bin_items(d).len() == 1);
        let item = ai_bin_items(&mut d)[0];
        let path = match &d.app().session.project.item(filmcraft_project::ItemId(item)).unwrap().as_media().unwrap().media {
            filmcraft_project::MediaRef::File { path } => PathBuf::from(path),
            other => panic!("not a file: {other:?}"),
        };
        assert_eq!(filmcraft_ai::read_sidecar(&path).unwrap().prompt, "A paper boat");
    });
}

/// After a Deny, the next Make that starts closes the dialog (no stale message holds it open
/// for a second, paid Make).
#[test]
fn deny_then_make_closes_the_dialog() {
    sandbox("ai_generate_ui::deny_then_make_closes_the_dialog", |dir| {
        let mut d = Driver::with_generate(dir, true);
        d.person_describes("A kite");
        d.person_clicks("ai.generate.make");
        d.wait_for("ai.generate.consent");
        let deny = d.button_at(craft_ai_egui::DENY);
        d.person_clicks_at(deny);
        assert!(d.has("ai.generate.message"), "Nothing was sent.");
        assert_eq!(d.pending(), 0);
        d.person_clicks("ai.generate.make");
        d.wait_for("ai.generate.consent");
        let allow = d.button_at(craft_ai_egui::ALLOW);
        d.person_clicks_at(allow);
        d.frames(3);
        assert!(!d.has("ai.generate.make"), "the dialog closed once the take started");
        d.wait_until("the result is imported", |d| ai_bin_items(d).len() == 1);
    });
}

/// A choice list the person left open takes no choice from control input.
#[test]
fn control_input_cannot_choose_in_an_open_select() {
    sandbox("ai_generate_ui::control_input_cannot_choose_in_an_open_select", |dir| {
        let mut d = Driver::with_generate(dir, true);
        d.person_clicks("ai.generate.shape");
        let ids = d.ids("ai.generate.shape");
        let square = ids.iter().find(|id| id.ends_with("1x1")).cloned().unwrap_or_else(|| panic!("the 1:1 row is listed: {ids:?}"));
        let _ = d.call("ui.click", json!({"id": square}));
        d.frames(3);
        assert_eq!(d.find_element("ai.generate.shape").unwrap()["value"], json!("9:16"), "the agent chose nothing");
        // the person can
        if !d.has(&square) {
            d.person_clicks("ai.generate.shape");
        }
        d.person_clicks(&square);
        assert_eq!(d.find_element("ai.generate.shape").unwrap()["value"], json!("1:1"));
    });
}

/// The start picture's whole path is shown: that file is uploaded.
#[test]
fn start_picture_path_is_shown() {
    sandbox("ai_generate_ui::start_picture_path_is_shown", |dir| {
        let mut d = Driver::with_generate(dir, true);
        d.person_clicks("ai.generate.cancel");
        let picture = dir.join("deep").join("start.png");
        std::fs::create_dir_all(picture.parent().unwrap()).unwrap();
        std::fs::write(&picture, png()).unwrap();
        d.exec("ai.openGenerate", json!({"start": picture.to_string_lossy()}));
        d.wait_for("ai.generate.startPath");
        let line = d.find_element("ai.generate.startPath").unwrap();
        assert!(line.to_string().contains("deep"), "the whole path: {line}");
    });
}

/// Shape and length are offered only for a clip to a service that takes them; otherwise the
/// dialog says the service sets them. A picture has no shape at all.
#[test]
fn shape_and_length_follow_the_service() {
    sandbox("ai_generate_ui::shape_and_length_follow_the_service", |dir| {
        let mut d = Driver::with_generate(dir, true);
        d.person_describes("Waves at night");
        d.wait_for("ai.generate.byService");
        assert!(!d.has("ai.generate.shape") && !d.has("ai.generate.length"), "{:?}", d.ids("ai.generate"));
        let ids = d.ids("ai.generate.kind");
        let picture = ids.iter().find(|id| id.ends_with("picture")).cloned().unwrap_or_else(|| panic!("a Picture segment: {ids:?}"));
        d.person_clicks(&picture);
        d.frames(2);
        assert!(!d.has("ai.generate.shape") && !d.has("ai.generate.byService"), "a picture has no shape: {:?}", d.ids("ai.generate"));
    });
}

/// With several takes the estimate says it is per take.
#[test]
fn estimate_is_per_take_with_variations() {
    sandbox("ai_generate_ui::estimate_is_per_take_with_variations", |dir| {
        let mut d = Driver::with_generate(dir, true);
        d.person_clicks("ai.generate.cancel");
        craft_ai_native::shared::SharedStore::at_default_location()
            .unwrap()
            .update(|store| {
                for c in &mut store.connections {
                    for m in &mut c.models {
                        m.pricing = Some(craft_ai_core::Pricing { per_image_micros: Some(40_000), ..Default::default() });
                    }
                }
            })
            .unwrap();
        d.exec("ai.openGenerate", json!({"variations": 3}));
        d.wait_for("ai.generate.make");
        d.person_describes("A comet");
        d.frames(2);
        let estimate = d.find_element("ai.generate.estimate").unwrap().to_string();
        assert!(estimate.contains("per take") && estimate.contains('3'), "{estimate}");
    });
}

/// An end picture (from a sidecar) is shown with its whole path while it will be sent, and is
/// dropped when the start picture changes.
#[test]
fn end_picture_is_shown_and_dropped_with_a_new_start() {
    sandbox("ai_generate_ui::end_picture_is_shown_and_dropped_with_a_new_start", |dir| {
        let mut d = Driver::with_generate(dir, true);
        d.person_clicks("ai.generate.cancel");
        let [made, start, end, other] = ["made.png", "first.png", "last.png", "other.png"].map(|n| dir.join(n));
        for p in [&made, &start, &end, &other] {
            std::fs::write(p, png()).unwrap();
        }
        let r = d.exec("file.import", json!({"paths": [made.to_string_lossy(), other.to_string_lossy()]}));
        let items: Vec<u64> = r["items"].as_array().unwrap().iter().map(|i| i.as_u64().unwrap()).collect();
        let side = filmcraft_ai::Sidecar {
            version: 1,
            tool: "animate-picture".into(),
            service: "Fake AI".into(),
            model: "fake-model".into(),
            prompt: "fly".into(),
            start: Some(start.clone()),
            end: Some(end.clone()),
            aspect: None,
            seconds: None,
            regenerate_of: None,
            created: 0,
        };
        filmcraft_ai::sidecar::write_sidecar(&made, &side).unwrap();
        d.exec("ai.openGenerate", json!({"item": items[0]}));
        d.wait_for("ai.generate.endPath");
        let line = d.find_element("ai.generate.endPath").unwrap().to_string();
        assert!(line.contains("last.png"), "{line}");
        // the person starts from the other picture selected in the project
        d.app().session.state.project_selection = vec![filmcraft_project::ItemId(items[1])];
        d.frames(2);
        d.person_clicks("ai.generate.start");
        let ids = d.ids("ai.generate.start");
        let selected = ids.iter().find(|id| id.ends_with("selected")).cloned().unwrap_or_else(|| panic!("a Selected row: {ids:?}"));
        d.person_clicks(&selected);
        d.frames(2);
        let start_line = d.find_element("ai.generate.startPath").unwrap().to_string();
        assert!(start_line.contains("other.png"), "{start_line}");
        assert!(!d.has("ai.generate.endPath"), "the old end picture is not sent with a new start");
    });
}
