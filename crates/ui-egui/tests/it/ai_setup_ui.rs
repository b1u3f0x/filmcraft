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

    /// Types `text` into the field `key` and presses Enter as the person at the keyboard does: the
    /// field is focused by a click, then the keys arrive as the window's own input, not as control
    /// input.
    fn person_types(&mut self, key: &str, text: &str) {
        self.click(key);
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
        d.click("settings.ai.budget.reset");
        assert!(!budget_path().exists(), "a reset by control input saves nothing either");
    });
}
