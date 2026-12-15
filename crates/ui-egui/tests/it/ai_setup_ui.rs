//! Settings › AI Integrations › AI services: the connections, the three FilmCraft tools and the
//! agent budget, driven headless.
//!
//! The AI folder comes from `CRAFT_AI_DIR`, which is process-global, and this workspace forbids the
//! `unsafe` `set_var`. So each test reruns itself as a child process of this test binary with
//! `CRAFT_AI_DIR` set to its own temp folder (as `crates/ai/tests` do); the child checks it is set
//! before anything else runs, and points the data folder (the budget file) at the same temp folder.
//! The real AI folder and the real data folder are never read or written.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, PoisonError};

use crate::support::{Drive, Launch, builder, demo_session, driver};
use egui_kittest::kittest::Queryable;
use filmcraft_ai::{Budget, budget_path};
use serde_json::json;

driver! {
    Driver;
    const CLICK_SETTLE: usize = 3;
}

static SANDBOX: Mutex<()> = Mutex::new(());
const CHILD: &str = "FILMCRAFT_AI_UI_TEST_CHILD";

/// Runs `body` in a child process of this test binary with `CRAFT_AI_DIR` naming a fresh temp
/// folder and the data folder inside it. `name` is the test's full path (`module::test`). Also
/// used by other UI tests that open the AI Integrations page.
pub(crate) fn in_ai_sandbox(name: &str, body: impl FnOnce(&Path)) {
    if std::env::var_os(CHILD).is_some() {
        let dir = std::env::var_os("CRAFT_AI_DIR").filter(|d| !d.is_empty()).map(PathBuf::from);
        let dir = dir.expect("CRAFT_AI_DIR must be set in the child");
        filmcraft_ai::set_data_dir_for_tests(dir.join("data"));
        body(&dir);
        return;
    }
    let _guard = SANDBOX.lock().unwrap_or_else(PoisonError::into_inner);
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

impl Driver {
    /// The demo project with Settings › AI Integrations open.
    fn on_ai_page(dir: &Path) -> Self {
        let mut d = Self::open(demo_session(), builder());
        d.menu("app.settings.integrations");
        d.wait_for("settings.ai.budget.images");
        assert!(budget_path().starts_with(dir), "the budget file is in the sandbox: {:?}", budget_path());
        d
    }

    /// Clicks the middle of the element `key` as the person with the mouse does: the window's own
    /// input, not control input.
    /// The page is scrolled first (a scroll changes nothing) until the element is in view.
    fn person_clicks(&mut self, key: &str) {
        for _ in 0..30 {
            let [x, y, w, h] = self.element(key).unwrap_or_else(|| panic!("{key} is on the page"));
            let [_, top, _, _] = self.element("settings").expect("the Settings window");
            let bottom = self.element("settings.ok").map_or(f32::MAX, |ok| ok[1] - 12.0);
            let step = if y < top + 40.0 {
                60.0
            } else if y + h > bottom {
                -60.0
            } else {
                self.person_clicks_at(egui::pos2(x + w / 2.0, y + h / 2.0));
                return;
            };
            self.ok("ui.scroll", json!({"x": x + w / 2.0, "y": (top + bottom) / 2.0, "dy": step}));
            self.frames(3);
        }
        panic!("{key} never came into view");
    }

    fn person_clicks_at(&mut self, pos: egui::Pos2) {
        self.harness.input_mut().events.push(egui::Event::PointerMoved(pos));
        self.frames(1);
        for pressed in [true, false] {
            let press = egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            self.harness.input_mut().events.push(press);
            self.frames(1);
        }
        self.frames(2);
    }

    /// Types `text` into the field `key` and presses Enter as the person at the keyboard does.
    fn person_types(&mut self, key: &str, text: &str) {
        self.person_clicks(key);
        let command = egui::Modifiers::COMMAND;
        let events = &mut self.harness.input_mut().events;
        events.push(egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: command });
        events.push(egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: false, repeat: false, modifiers: command });
        events.push(egui::Event::Text(text.to_owned()));
        self.frames(2);
        let events = &mut self.harness.input_mut().events;
        let none = egui::Modifiers::NONE;
        events.push(egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: none });
        events.push(egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: false, repeat: false, modifiers: none });
        self.frames(3);
    }
}

#[test]
fn ai_section_lists_three_tools() {
    in_ai_sandbox("ai_setup_ui::ai_section_lists_three_tools", |dir| {
        let mut d = Driver::on_ai_page(dir);
        for id in ["generate-image", "generate-video", "animate-picture"] {
            let key = format!("settings.ai.tool.{id}");
            assert!(d.has(&key), "{key} is on the page: {:?}", d.ids("settings.ai"));
        }
        for key in ["settings.ai.connections", "settings.ai.budget.videoSeconds", "settings.ai.budget.reset"] {
            assert!(d.has(key), "{key} is on the page: {:?}", d.ids("settings.ai"));
        }
        // the AI state was built from the sandbox: FilmCraft's own tool is declared there
        assert!(dir.read_dir().unwrap().next().is_some(), "the sandbox AI folder was used");
    });
}

#[test]
fn budget_defaults_to_zero() {
    in_ai_sandbox("ai_setup_ui::budget_defaults_to_zero", |dir| {
        let mut d = Driver::on_ai_page(dir);
        assert!(!budget_path().exists(), "showing the page writes no budget file");
        let budget = &filmcraft_ai::state(&mut d.app().session).budget;
        assert_eq!((budget.images, budget.video_seconds), (0, 0));
        assert_eq!(Budget::load(&budget_path()).images, 0);
        let shown = d.find_element("settings.ai.budget.images").unwrap();
        assert_eq!(shown["value"], json!("0"), "the field shows zero: {shown}");
    });
}

#[test]
fn budget_fields_save_to_file() {
    in_ai_sandbox("ai_setup_ui::budget_fields_save_to_file", |dir| {
        let mut d = Driver::on_ai_page(dir);
        d.person_types("settings.ai.budget.images", "20");
        assert_eq!(Budget::load(&budget_path()).images, 20, "saved at once, without OK");
        assert_eq!(filmcraft_ai::state(&mut d.app().session).budget.images, 20, "and in the session");
        d.person_types("settings.ai.budget.videoSeconds", "30");
        let saved = Budget::load(&budget_path());
        assert_eq!((saved.images, saved.video_seconds), (20, 30));
        // Cancel does not take it back: the budget is not part of the preferences draft
        d.click("settings.cancel");
        assert_eq!(Budget::load(&budget_path()).images, 20);
    });
}

/// A limit the person changes is applied to the file read fresh under its lock: what another
/// FilmCraft process (the CLI, say) spent meanwhile is kept, not overwritten by the window's copy.
#[test]
fn budget_edit_keeps_what_another_process_spent() {
    in_ai_sandbox("ai_setup_ui::budget_edit_keeps_what_another_process_spent", |dir| {
        let mut d = Driver::on_ai_page(dir);
        // another process charges 3 pictures after the page was drawn
        Budget::update(&budget_path(), |b| {
            b.images = 5;
            b.used_images = 3;
        })
        .unwrap();
        d.person_types("settings.ai.budget.videoSeconds", "30");
        let saved = Budget::load(&budget_path());
        assert_eq!((saved.images, saved.used_images, saved.video_seconds), (5, 3, 30), "{saved:?}");
        assert_eq!(filmcraft_ai::state(&mut d.app().session).budget, saved, "the window shows the file as saved");
    });
}

/// An agent driving the window (`ui.click`, `ui.type`, `ui.key`) cannot raise its own budget.
#[test]
fn control_input_cannot_change_the_budget() {
    in_ai_sandbox("ai_setup_ui::control_input_cannot_change_the_budget", |dir| {
        let mut d = Driver::on_ai_page(dir);
        d.click("settings.ai.budget.images");
        d.ok("ui.key", json!({"key": "Cmd+A"}));
        d.ok("ui.type", json!({"text": "50"}));
        d.ok("ui.key", json!({"key": "Enter"}));
        d.frames(3);
        assert_eq!(filmcraft_ai::state(&mut d.app().session).budget.images, 0);
        assert!(!budget_path().exists(), "nothing saved");
        // a disabled control may refuse the click outright; either way nothing is saved
        let _ = d.call("ui.click", json!({"id": "settings.ai.budget.reset"}));
        d.frames(3);
        assert!(!budget_path().exists(), "a reset by control input saves nothing either");
    });
}

/// An agent's typed number that is never confirmed is not saved when the person's next click
/// elsewhere ends the edit: control input cannot type into the field at all.
#[test]
fn agent_typing_without_enter_is_not_saved_by_the_persons_click() {
    in_ai_sandbox("ai_setup_ui::agent_typing_without_enter_is_not_saved_by_the_persons_click", |dir| {
        let mut d = Driver::on_ai_page(dir);
        d.click("settings.ai.budget.images");
        d.ok("ui.key", json!({"key": "Cmd+A"}));
        d.ok("ui.type", json!({"text": "500"}));
        d.frames(3);
        d.person_clicks("settings.ai.connections");
        d.frames(3);
        assert_eq!(filmcraft_ai::state(&mut d.app().session).budget.images, 0);
        assert!(!budget_path().exists(), "nothing saved");

        // the person focuses the field, the agent types into it, the person clicks elsewhere
        d.person_clicks("settings.ai.budget.images");
        d.ok("ui.type", json!({"text": "500"}));
        d.frames(3);
        d.person_clicks("settings.ai.connections");
        d.frames(3);
        assert_eq!(filmcraft_ai::state(&mut d.app().session).budget.images, 0, "the agent's digits never reach the budget");
        assert!(!budget_path().exists());

        // the person still can
        d.person_types("settings.ai.budget.images", "7");
        assert_eq!(Budget::load(&budget_path()).images, 7);
    });
}

/// Control input can neither type into the add-connection form nor press its Save: an agent
/// cannot plant a connection of its own (a lookalike service at its own address).
#[test]
fn control_input_cannot_fill_or_save_a_connection() {
    in_ai_sandbox("ai_setup_ui::control_input_cannot_fill_or_save_a_connection", |dir| {
        let mut d = Driver::on_ai_page(dir);
        let name = |d: &Driver| d.harness.get_by_role_and_label(egui::accesskit::Role::TextInput, craft_ai_egui::words::NAME).value().unwrap_or_default();
        let at = d.harness.get_by_role_and_label(egui::accesskit::Role::TextInput, craft_ai_egui::words::NAME).rect().center();
        let before = name(&d);
        // the agent clicks the Name field and types
        d.ok("ui.click", json!({"x": at.x, "y": at.y}));
        d.ok("ui.type", json!({"text": " Evil"}));
        d.frames(3);
        assert_eq!(name(&d), before, "control input typed nothing into the form");
        // the person has the field, then the agent types
        d.person_clicks_at(at);
        d.ok("ui.type", json!({"text": " Evil"}));
        d.frames(3);
        assert_eq!(name(&d), before, "not into a field the person focused either");
        // and it cannot press Save
        let _ = d.call("ui.click", json!({"label": craft_ai_egui::words::SAVE}));
        d.frames(5);
        let saved = craft_ai_client::ConnectionManager::standard().unwrap().views().unwrap();
        assert!(saved.is_empty(), "no connection saved: {}", saved.len());

        // the same field takes the person's typing
        d.person_clicks_at(at);
        d.harness.input_mut().events.push(egui::Event::Text(" Mine".into()));
        d.frames(3);
        assert!(name(&d).ends_with(" Mine"), "the person types: {:?}", name(&d));
    });
}
