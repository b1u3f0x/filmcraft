//! Drama Studio: the panel from the Window menu, the stage list, person-only approval and edits,
//! and the cap shown before a paid run. Same sandbox as `ai_setup_ui` (a child process per test
//! with its own AI and data folders); nothing is sent to any AI service here.

use std::path::Path;

use crate::ai_setup_ui::in_ai_sandbox;
use crate::support::{Drive, Launch, builder, demo_session, driver};
use filmcraft_drama::model::{Character, Episode, Line, Location, Outfit, Scene, Shot, Stage, Status};
use filmcraft_drama::{state, store};
use filmcraft_engine::Session;
use serde_json::json;

driver! {
    Driver;
    const CLICK_SETTLE: usize = 3;
}

fn sandbox(name: &str, body: impl FnOnce(&Path)) {
    in_ai_sandbox(name, |dir| {
        filmcraft_ai::install();
        filmcraft_drama::install();
        body(dir);
    });
}

/// The demo project saved in `dir`, with a series beside it whose cast and one shot are filled in.
fn saved_with_series(dir: &Path) -> Session {
    let mut s = demo_session();
    s.execute("file.saveAs", json!({"path": dir.join("Show.fcproj").to_string_lossy()})).unwrap();
    s.execute("drama.new", json!({"title": "Second Chances"})).unwrap();
    let series = state(&mut s).series.as_mut().unwrap();
    series.characters =
        vec![Character { id: "mia".into(), name: "Mia".into(), outfits: vec![Outfit { name: "office".into(), ..Outfit::default() }], ..Character::default() }];
    series.locations = vec![Location { id: "lobby".into(), name: "Lobby".into(), ..Location::default() }];
    let shot = Shot {
        number: 1,
        location: "lobby".into(),
        seconds: 3.0,
        lines: vec![Line { speaker: "mia".into(), text: "Hello".into(), ..Line::default() }],
        ..Shot::default()
    };
    series.episodes =
        vec![Episode { number: 1, title: "One".into(), scenes: vec![Scene { number: 1, shots: vec![shot], ..Scene::default() }], ..Episode::default() }];
    filmcraft_drama::save_open(&mut s).unwrap();
    s
}

impl Driver {
    fn with_drama(s: Session) -> Self {
        let mut d = Self::open(s, builder());
        d.ok("ui.menu.invoke", json!({"id": "window.panel.DramaStudio"}));
        d.wait_for("drama");
        d
    }

    /// The person clicks the middle of `key` with the mouse: the window's own input.
    fn person_clicks(&mut self, key: &str) {
        let [x, y, w, h] = self.element(key).unwrap_or_else(|| panic!("{key} is shown"));
        let at = egui::pos2(x + w / 2.0, y + h / 2.0);
        self.harness.input_mut().events.push(egui::Event::PointerMoved(at));
        self.frames(1);
        for pressed in [true, false] {
            let press = egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            self.harness.input_mut().events.push(press);
            self.frames(1);
        }
        self.frames(2);
    }

    fn series(&mut self) -> filmcraft_drama::model::Series {
        let folder = state(&mut self.app().session).folder.clone().expect("a series is open");
        store::load(&folder).unwrap()
    }

    fn set_stage(&mut self, stage: Stage, status: Status) {
        let s = &mut self.app().session;
        state(s).series.as_mut().unwrap().set_stage(stage, status, "");
        filmcraft_drama::save_open(s).unwrap();
        self.frames(2);
    }
}

#[test]
fn window_menu_opens_drama_studio() {
    sandbox("drama_ui::window_menu_opens_drama_studio", |_| {
        let mut d = Driver::with_drama(demo_session());
        assert!(d.app().ui.dock.contains(&filmcraft_ui_egui::dock::PanelKind::DramaStudio));
    });
}

#[test]
fn no_project_saved_shows_save_first() {
    sandbox("drama_ui::no_project_saved_shows_save_first", |_| {
        let mut d = Driver::with_drama(demo_session());
        d.wait_for("drama.saveFirst");
        assert!(!d.has("drama.stage.story"), "no stages before there is a series");
    });
}

#[test]
fn stage_list_shows_status_marks() {
    sandbox("drama_ui::stage_list_shows_status_marks", |dir| {
        let mut d = Driver::with_drama(saved_with_series(dir));
        d.wait_for("drama.stage.story");
        d.set_stage(Stage::Story, Status::Approved);
        d.set_stage(Stage::Episodes, Status::Ready);
        d.set_stage(Stage::Cast, Status::Stale);
        d.set_stage(Stage::References, Status::Running);
        let label = |d: &mut Driver, st: &str| d.find_element(&format!("drama.stage.{st}")).unwrap()["label"].as_str().unwrap().to_owned();
        assert!(label(&mut d, "story").starts_with('✓'), "{}", label(&mut d, "story"));
        assert!(label(&mut d, "episodes").starts_with('●'));
        assert!(label(&mut d, "cast").starts_with('!'));
        assert!(label(&mut d, "references").starts_with('…'));
        assert!(!label(&mut d, "shotlist").starts_with(['✓', '●', '!', '…']));
    });
}

#[test]
fn approve_is_disabled_in_agent_passes() {
    sandbox("drama_ui::approve_is_disabled_in_agent_passes", |dir| {
        let mut d = Driver::with_drama(saved_with_series(dir));
        d.set_stage(Stage::Story, Status::Ready);
        d.person_clicks("drama.stage.story");
        d.wait_for("drama.approve");
        d.click("drama.approve");
        d.frames(3);
        assert_eq!(d.series().stage(Stage::Story), Status::Ready, "an agent's click approves nothing");
        d.person_clicks("drama.approve");
        d.wait_until("the person approved", |d| d.series().stage(Stage::Story) == Status::Approved);
    });
}

#[test]
fn shot_table_edit_saves_and_marks_later_stages_stale() {
    sandbox("drama_ui::shot_table_edit_saves_and_marks_later_stages_stale", |dir| {
        let mut d = Driver::with_drama(saved_with_series(dir));
        for st in [Stage::Story, Stage::Episodes, Stage::Cast, Stage::References, Stage::ShotList, Stage::Voices] {
            d.set_stage(st, Status::Approved);
        }
        d.person_clicks("drama.stage.shotlist");
        d.wait_for("drama.shot.1.line.1");
        d.person_clicks("drama.shot.1.line.1");
        d.harness.input_mut().events.push(egui::Event::Text("!".into()));
        d.frames(3);
        d.wait_until("the edit is saved", |d| d.series().episodes[0].scenes[0].shots[0].lines[0].text.contains('!'));
        let series = d.series();
        assert_eq!(series.stage(Stage::ShotList), Status::Approved, "the edited stage keeps its approval");
        assert_eq!(series.stage(Stage::Voices), Status::Stale);
    });
}

#[test]
fn references_show_the_cap_before_making() {
    sandbox("drama_ui::references_show_the_cap_before_making", |dir| {
        let mut d = Driver::with_drama(saved_with_series(dir));
        d.person_clicks("drama.stage.references");
        d.wait_for("drama.references.cap");
        let cap = d.find_element("drama.references.cap").unwrap();
        let text = format!("{}{}", cap["label"].as_str().unwrap_or_default(), cap["value"].as_str().unwrap_or_default());
        // one outfit and one plate, two candidates each
        assert!(text.contains("4 pictures; 40 left in this series' cap"), "{cap}");
    });
}

#[test]
fn a_stale_stage_can_be_approved_in_the_panel() {
    sandbox("drama_ui::a_stale_stage_can_be_approved_in_the_panel", |dir| {
        let mut d = Driver::with_drama(saved_with_series(dir));
        d.set_stage(Stage::Story, Status::Approved);
        d.set_stage(Stage::Episodes, Status::Stale);
        d.person_clicks("drama.stage.episodes");
        d.wait_for("drama.approve");
        d.person_clicks("drama.approve");
        d.wait_until("Episodes is approved as it is", |d| d.series().stage(Stage::Episodes) == Status::Approved);
    });
}

#[test]
fn the_person_can_reset_the_caps_count_and_it_marks_nothing_stale() {
    sandbox("drama_ui::the_person_can_reset_the_caps_count_and_it_marks_nothing_stale", |dir| {
        let mut d = Driver::with_drama(saved_with_series(dir));
        for st in [Stage::Story, Stage::Episodes, Stage::Cast, Stage::References, Stage::ShotList] {
            d.set_stage(st, Status::Approved);
        }
        {
            let s = &mut d.app().session;
            state(s).series.as_mut().unwrap().cap.used_images = 40;
            filmcraft_drama::save_open(s).unwrap();
        }
        d.person_clicks("drama.stage.references");
        d.wait_for("drama.cap.images");
        d.wait_for("drama.cap.reset");
        d.person_clicks("drama.cap.reset");
        d.wait_until("the count is reset", |d| d.series().cap.used_images == 0);
        assert_eq!(d.series().stage(Stage::ShotList), Status::Approved, "the cap is not a result: nothing goes stale");
    });
}

#[test]
fn play_sounds_the_line() {
    sandbox("drama_ui::play_sounds_the_line", |dir| {
        let mut d = Driver::with_drama(saved_with_series(dir));
        for st in [Stage::Story, Stage::Episodes, Stage::Cast, Stage::References, Stage::ShotList] {
            d.set_stage(st, Status::Approved);
        }
        {
            let s = &mut d.app().session;
            state(s).series.as_mut().unwrap().characters[0].voice.voice = "basic-female".into();
            filmcraft_drama::save_open(s).unwrap();
        }
        d.person_clicks("drama.stage.voices");
        d.wait_for("drama.voice.1.1");
        d.person_clicks("drama.voice.1.1");
        // with no audio device (as on a test machine) playing says so instead of staying silent
        d.wait_until("the line plays, or says why it cannot", |d| {
            d.app().playback.tts_preview || d.find_element("drama.message").is_some_and(|m| m.to_string().contains("audio"))
        });
    });
}
