//! Stage 4, References: candidate pictures per outfit and location, picks, the cap, the library.

mod common;

use std::sync::atomic::Ordering;

use common::*;
use filmcraft_drama::model::{Stage, Status};
use filmcraft_drama::{state, store};
use filmcraft_engine::Session;
use serde_json::json;

fn on_disk(s: &mut Session) -> filmcraft_drama::model::Series {
    store::load(&state(s).folder.clone().unwrap()).unwrap()
}

#[test]
fn references_make_candidates_per_outfit_and_plate() {
    with_ai_dir("references_make_candidates_per_outfit_and_plate", |dir| {
        let mut s = Session::default();
        setup_ai(&mut s);
        set_budget(&mut s, 100, 0);
        let project = project_with_series(&mut s, dir, "Show", "T");
        cast_two(&mut s);
        let v = s.execute("drama.references", json!({"candidates": 2, "wait": true})).unwrap();
        assert_eq!(v["status"], json!("ready"), "{v}");
        assert_eq!(IMAGE_SUBMITS.load(Ordering::SeqCst), 8, "(2 + 1 outfits + 1 plate) × 2");
        let series = on_disk(&mut s);
        let folder = store::folder_for(&project);
        for c in &series.characters {
            for o in &c.outfits {
                assert_eq!(o.reference.candidates.len(), 2, "{} {}", c.id, o.name);
                for p in &o.reference.candidates {
                    assert!(p.starts_with(std::path::Path::new("characters").join(&c.id)), "relative to the series folder: {}", p.display());
                    assert!(folder.join(p).exists());
                }
            }
        }
        assert_eq!(series.locations[0].plate.candidates.len(), 2);
        assert!(series.locations[0].plate.candidates[0].starts_with("locations"));
        assert_eq!(series.cap.used_images, 8);
        assert_eq!(series.stage(Stage::References), Status::Ready);
    });
}

#[test]
fn over_the_cap_nothing_is_sent() {
    with_ai_dir("over_the_cap_nothing_is_sent", |dir| {
        let mut s = Session::default();
        setup_ai(&mut s);
        set_budget(&mut s, 100, 0);
        project_with_series(&mut s, dir, "Show", "T");
        cast_two(&mut s);
        state(&mut s).series.as_mut().unwrap().cap.used_images = 35;
        let e = s.execute("drama.references", json!({"candidates": 2})).unwrap_err().to_string();
        assert!(e.contains("This run would make 8 pictures; 5 left in this series' cap"), "{e}");
        assert_eq!(IMAGE_SUBMITS.load(Ordering::SeqCst), 0);
    });
}

#[test]
fn an_agent_over_budget_is_refused() {
    with_ai_dir("an_agent_over_budget_is_refused", |dir| {
        let mut s = Session::default();
        setup_ai(&mut s);
        set_budget(&mut s, 3, 0);
        project_with_series(&mut s, dir, "Show", "T");
        cast_two(&mut s);
        let e = s.execute("drama.references", json!({"candidates": 2})).unwrap_err().to_string();
        assert!(e.contains("over the AI budget for agents"), "{e}");
        assert_eq!(IMAGE_SUBMITS.load(Ordering::SeqCst), 0, "nothing sent, not even the first few");
        assert_eq!(on_disk(&mut s).cap.used_images, 0);
    });
}

#[test]
fn one_character_only() {
    with_ai_dir("one_character_only", |dir| {
        let mut s = Session::default();
        setup_ai(&mut s);
        set_budget(&mut s, 100, 0);
        project_with_series(&mut s, dir, "Show", "T");
        cast_two(&mut s);
        s.execute("drama.references", json!({"what": "character", "id": "leo", "candidates": 1, "wait": true})).unwrap();
        assert_eq!(IMAGE_SUBMITS.load(Ordering::SeqCst), 1);
        let e = s.execute("drama.references", json!({"what": "character", "id": "nobody"})).unwrap_err().to_string();
        assert!(e.contains("nobody"), "{e}");
    });
}

#[test]
fn pick_and_undo_restore_the_previous_choice() {
    with_ai_dir("pick_and_undo_restore_the_previous_choice", |dir| {
        let mut s = Session::default();
        setup_ai(&mut s);
        set_budget(&mut s, 100, 0);
        project_with_series(&mut s, dir, "Show", "T");
        cast_two(&mut s);
        s.execute("drama.references", json!({"candidates": 2, "wait": true})).unwrap();
        let mia = |s: &mut Session| on_disk(s).characters[0].outfits[1].reference.clone();
        s.execute("drama.pick", json!({"character": "mia", "outfit": "wedding", "candidate": 1})).unwrap();
        assert_eq!(mia(&mut s).chosen, Some(1));
        s.execute("drama.pick", json!({"character": "mia", "outfit": "wedding", "candidate": 0})).unwrap();
        s.execute("drama.undoPick", json!({"character": "mia", "outfit": "wedding"})).unwrap();
        assert_eq!(mia(&mut s).chosen, Some(1));
        s.execute("drama.undoPick", json!({"character": "mia", "outfit": "wedding"})).unwrap();
        assert_eq!(mia(&mut s).chosen, None);
        assert!(s.execute("drama.undoPick", json!({"character": "mia", "outfit": "wedding"})).is_err(), "nothing left to undo");
        assert!(s.execute("drama.pick", json!({"character": "mia", "outfit": "wedding", "candidate": 7})).is_err());
        s.execute("drama.pick", json!({"location": "lobby", "candidate": 0})).unwrap();
        assert_eq!(on_disk(&mut s).locations[0].plate.chosen, Some(0));
    });
}

#[test]
fn library_round_trip_between_two_series() {
    with_ai_dir("library_round_trip_between_two_series", |dir| {
        let mut s = Session::default();
        setup_ai(&mut s);
        set_budget(&mut s, 100, 0);
        project_with_series(&mut s, dir, "First", "First");
        cast_two(&mut s);
        s.execute("drama.references", json!({"what": "character", "id": "mia", "candidates": 1, "wait": true})).unwrap();
        s.execute("drama.pick", json!({"character": "mia", "outfit": "office", "candidate": 0})).unwrap();
        let e = s.execute("drama.library", json!({"action": "saveCharacter", "id": "leo"})).unwrap_err().to_string();
        assert!(e.contains("Pick"), "a character needs a chosen picture: {e}");
        s.execute("drama.library", json!({"action": "saveCharacter", "id": "mia"})).unwrap();
        let list = s.execute("drama.library", json!({"action": "list"})).unwrap();
        assert_eq!(list["entries"][0]["name"], json!("Mia"));
        let entry = list["entries"][0]["id"].as_str().unwrap().to_owned();

        s.execute("file.newProject", json!({})).unwrap();
        let second = project_with_series(&mut s, dir, "Second", "Second");
        s.execute("drama.library", json!({"action": "use", "id": entry})).unwrap();
        let series = on_disk(&mut s);
        let mia = &series.characters[0];
        assert_eq!((mia.id.as_str(), mia.fixed_look.as_str()), ("mia", "dark bob"));
        let office = &mia.outfits[0];
        assert_eq!(office.reference.chosen, Some(0));
        let pic = office.reference.chosen_path().unwrap();
        assert!(pic.starts_with(std::path::Path::new("characters").join("mia")), "{}", pic.display());
        assert!(store::folder_for(&second).join(pic).exists());
        assert!(mia.outfits.iter().skip(1).all(|o| o.reference.candidates.is_empty()), "outfits without a pick come without pictures");
        s.execute("drama.library", json!({"action": "use", "id": entry})).unwrap();
        assert_eq!(on_disk(&mut s).characters[1].id, "mia-2", "a second use gets its own id");
    });
}
