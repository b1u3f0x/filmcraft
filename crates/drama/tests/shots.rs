//! Stage 5, Shot list: three Write passes per episode (shots, camera, acting).

mod common;

use std::sync::atomic::Ordering;

use common::*;
use filmcraft_drama::model::{Episode, Stage, Status};
use filmcraft_drama::{state, store};
use filmcraft_engine::Session;
use serde_json::{Value, json};

fn on_disk(s: &mut Session) -> filmcraft_drama::model::Series {
    store::load(&state(s).folder.clone().unwrap()).unwrap()
}

/// A series with an approved cast (Mia, Leo, the lobby), one episode and References approved.
fn ready_for_shots(s: &mut Session, dir: &std::path::Path) {
    project_with_series(s, dir, "Show", "T");
    state(s).series.as_mut().unwrap().episodes = vec![Episode { number: 1, title: "One".into(), text: "Mia sees Leo.".into(), ..Episode::default() }];
    cast_two(s);
    approve_through(s, Stage::References);
}

fn shots_reply() -> Value {
    json!({"scenes": [{"number": 1, "title": "Lobby", "location": "lobby", "shots": [
        {"number": 1, "location": "lobby", "cast": [{"character": "mia", "outfit": "wedding"}], "action": "Mia enters.", "lines": [], "seconds": 2},
        {"number": 2, "location": "", "cast": [{"character": "leo", "outfit": ""}, {"character": "mia", "outfit": "wedding"}], "action": "Leo turns.",
         "lines": [{"speaker": "leo", "text": "You came.", "emotion": "quiet"}], "continues": true},
        {"number": 3, "location": "lobby", "cast": [], "action": "The doors close.", "lines": [], "seconds": 40},
    ]}]})
}

fn camera_reply() -> Value {
    json!({"shots": [
        {"number": 1, "shot_type": "Wide", "camera": "Static", "look_notes": "warm"},
        {"number": 2, "shot_type": "Over-the-shoulder", "camera": "Push-in", "look_notes": "soft"},
    ]})
}

fn acting_reply() -> Value {
    json!({"shots": [{"number": 2, "acting": [{"character": "leo", "notes": "hides his nerves"}]}]})
}

#[test]
fn three_passes_build_the_shot_list() {
    with_ai_dir("three_passes_build_the_shot_list", |dir| {
        let mut s = Session::default();
        setup_ai(&mut s);
        ready_for_shots(&mut s, dir);
        script("shots", &[&shots_reply().to_string()]);
        script("camera", &[&camera_reply().to_string()]);
        script("acting", &[&acting_reply().to_string()]);
        let v = s.execute("drama.shotList", json!({"episode": 1, "wait": true})).unwrap();
        assert_eq!(v["status"], json!("ready"), "{v}");
        assert_eq!(TEXT_SUBMITS.load(Ordering::SeqCst), 3);
        let p = prompts();
        assert!(p[1].contains("You came."), "the camera pass sees the shots: {}", p[1]);
        assert!(p[2].contains("Over-the-shoulder"), "the acting pass sees the camera choices");
        let series = on_disk(&mut s);
        let shots = &series.episodes[0].scenes[0].shots;
        assert_eq!(shots.len(), 3);
        assert_eq!((shots[1].shot_type.as_str(), shots[1].camera.as_str()), ("Over-the-shoulder", "Push-in"));
        assert_eq!(shots[1].location, "lobby", "an empty location is the scene's");
        assert_eq!(shots[1].cast[0].outfit, "suit", "an empty outfit is the character's first");
        assert_eq!(shots[1].cast[0].acting, "hides his nerves");
        assert_eq!(shots[1].lines[0].speaker, "leo");
        assert!(shots[1].continues);
        assert_eq!(shots[0].seconds, 2.0);
        assert_eq!(shots[1].seconds, 3.0, "no length given");
        assert_eq!(shots[2].seconds, 3.0, "40 s is outside 1–15");
        assert_eq!(series.stage(Stage::ShotList), Status::Ready);
    });
}

#[test]
fn an_unknown_character_fails_the_reply() {
    with_ai_dir("an_unknown_character_fails_the_reply", |dir| {
        let mut s = Session::default();
        setup_ai(&mut s);
        ready_for_shots(&mut s, dir);
        let mut bad = shots_reply();
        bad["scenes"][0]["shots"][0]["cast"][0]["character"] = json!("zoe");
        script("shots", &[&bad.to_string()]);
        let v = s.execute("drama.shotList", json!({"episode": 1, "wait": true})).unwrap();
        assert_eq!(v["status"], json!("failed"), "{v}");
        assert!(v["message"].as_str().unwrap().contains("zoe"), "{v}");
        assert_eq!(TEXT_SUBMITS.load(Ordering::SeqCst), 2, "retried once");
        assert!(on_disk(&mut s).episodes[0].scenes.is_empty());
    });
}

#[test]
fn camera_pass_for_a_missing_shot_fails() {
    with_ai_dir("camera_pass_for_a_missing_shot_fails", |dir| {
        let mut s = Session::default();
        setup_ai(&mut s);
        ready_for_shots(&mut s, dir);
        script("shots", &[&shots_reply().to_string()]);
        let mut cam = camera_reply();
        cam["shots"][1]["number"] = json!(9);
        script("camera", &[&cam.to_string()]);
        let v = s.execute("drama.shotList", json!({"episode": 1, "wait": true})).unwrap();
        assert_eq!(v["status"], json!("failed"), "{v}");
        assert!(v["message"].as_str().unwrap().contains('9'), "{v}");
        assert_eq!(TEXT_SUBMITS.load(Ordering::SeqCst), 3, "shots, then camera twice");
    });
}

#[test]
fn lip_sync_friendly_is_passed_to_the_template() {
    with_ai_dir("lip_sync_friendly_is_passed_to_the_template", |dir| {
        let mut s = Session::default();
        setup_ai(&mut s);
        ready_for_shots(&mut s, dir);
        script("shots", &["not json"]);
        s.execute("drama.shotList", json!({"episode": 1, "wait": true})).unwrap();
        assert!(prompts()[0].contains("over-the-shoulder"));
        s.execute("drama.set", json!({"path": "/lip_sync_friendly", "value": false})).unwrap();
        approve_through(&mut s, Stage::References);
        s.execute("drama.shotList", json!({"episode": 1, "wait": true})).unwrap();
        assert!(!prompts()[2].contains("over-the-shoulder"));
    });
}

#[test]
fn rerunning_marks_voices_and_animatic_stale() {
    with_ai_dir("rerunning_marks_voices_and_animatic_stale", |dir| {
        let mut s = Session::default();
        setup_ai(&mut s);
        ready_for_shots(&mut s, dir);
        {
            let series = state(&mut s).series.as_mut().unwrap();
            series.set_stage(Stage::Voices, Status::Approved, "");
            series.set_stage(Stage::Animatic, Status::Ready, "");
        }
        script("shots", &[&shots_reply().to_string()]);
        script("camera", &[&camera_reply().to_string()]);
        script("acting", &[&acting_reply().to_string()]);
        s.execute("drama.shotList", json!({"episode": 1, "wait": true})).unwrap();
        let series = on_disk(&mut s);
        assert_eq!(series.stage(Stage::Voices), Status::Stale);
        assert_eq!(series.stage(Stage::Animatic), Status::Stale);
        assert!(s.execute("drama.shotList", json!({"episode": 4})).unwrap_err().to_string().contains("episode 4"));
    });
}
