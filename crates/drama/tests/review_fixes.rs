//! The final review's findings, each pinned by a test.

mod common;

use common::*;
use filmcraft_ai::Caller;
use filmcraft_drama::model::{Episode, Line, Scene, Shot, Stage, Status};
use filmcraft_drama::{approve, state, store};
use filmcraft_engine::Session;
use serde_json::json;

fn on_disk(s: &mut Session) -> filmcraft_drama::model::Series {
    store::load(&state(s).folder.clone().unwrap()).unwrap()
}

fn words(n: usize) -> String {
    vec!["story"; n].join(" ")
}

/// C1: running Episodes again keeps each episode's shot list and animatic versions.
#[test]
fn rerunning_episodes_keeps_shots_and_versions() {
    with_ai_dir("rerunning_episodes_keeps_shots_and_versions", |dir| {
        let mut s = Session::default();
        setup_ai(&mut s);
        project_with_series(&mut s, dir, "Show", "T");
        {
            let series = state(&mut s).series.as_mut().unwrap();
            series.episodes = vec![Episode {
                number: 1,
                title: "Old".into(),
                scenes: vec![Scene { number: 1, shots: vec![Shot { number: 1, action: "hand edit".into(), ..Shot::default() }], ..Scene::default() }],
                sequences: vec![7],
                ..Episode::default()
            }];
        }
        approve_through(&mut s, Stage::Story);
        let reply = json!({"episodes": [
            {"title": "New", "summary": "", "hook": "h", "text": words(200)},
            {"title": "Two", "summary": "", "hook": "", "text": words(200)},
        ]});
        script("episodes", &[&reply.to_string()]);
        let v = s.execute("drama.splitEpisodes", json!({"wait": true})).unwrap();
        assert_eq!(v["status"], json!("ready"), "{v}");
        let series = on_disk(&mut s);
        assert_eq!(series.episodes[0].title, "New");
        assert_eq!(series.episodes[0].scenes[0].shots[0].action, "hand edit", "the shot list is kept until it runs again");
        assert_eq!(series.episodes[0].sequences, [7], "the animatic versions are kept");
        assert!(series.episodes[1].scenes.is_empty());
    });
}

/// C1: running Cast again keeps the pictures, picks and voices of characters and locations it finds again.
#[test]
fn rerunning_cast_keeps_pictures_picks_and_voices() {
    with_ai_dir("rerunning_cast_keeps_pictures_picks_and_voices", |dir| {
        let mut s = Session::default();
        setup_ai(&mut s);
        project_with_series(&mut s, dir, "Show", "T");
        cast_two(&mut s);
        {
            let series = state(&mut s).series.as_mut().unwrap();
            let wedding = &mut series.characters[0].outfits[1].reference;
            wedding.candidates = vec!["characters/mia/a.png".into(), "characters/mia/b.png".into()];
            wedding.chosen = Some(1);
            series.characters[0].voice.voice = "basic-male".into();
            series.locations[0].plate.candidates = vec!["locations/l.png".into()];
            series.locations[0].plate.chosen = Some(0);
            series.set_stage(Stage::Cast, Status::Ready, "");
        }
        approve_through(&mut s, Stage::Episodes);
        let reply = json!({
            "characters": [{"name": "Mia", "fixed_look": "new look", "outfits": [{"name": "wedding", "look": "green"}, {"name": "gym", "look": "track suit"}]}],
            "locations": [{"name": "Lobby", "description": "marble"}],
        });
        script("cast", &[&reply.to_string()]);
        let v = s.execute("drama.extractCast", json!({"wait": true})).unwrap();
        assert_eq!(v["status"], json!("ready"), "{v}");
        let series = on_disk(&mut s);
        let mia = &series.characters[0];
        assert_eq!(mia.fixed_look, "new look");
        assert_eq!(mia.voice.voice, "basic-male", "the chosen voice is kept");
        assert_eq!(mia.outfits[0].reference.chosen, Some(1), "the paid-for pick is kept");
        assert_eq!(mia.outfits[0].reference.candidates.len(), 2);
        assert!(mia.outfits[1].reference.candidates.is_empty(), "a new outfit has none");
        assert_eq!(series.locations[0].plate.chosen, Some(0));
    });
}

/// I1: a stage that went out of date can be approved again as it is.
#[test]
fn a_stale_stage_can_be_approved_again() {
    with_ai_dir("a_stale_stage_can_be_approved_again", |dir| {
        let mut s = Session::default();
        project_with_series(&mut s, dir, "Show", "T");
        approve_through(&mut s, Stage::ShotList);
        state(&mut s).series.as_mut().unwrap().set_stage(Stage::References, Status::Stale, "");
        approve(&mut s, Stage::References, Caller::Person).unwrap();
        assert_eq!(on_disk(&mut s).stage(Stage::References), Status::Approved);
        // but not while the stage before it is not approved
        state(&mut s).series.as_mut().unwrap().set_stage(Stage::Episodes, Status::Stale, "");
        state(&mut s).series.as_mut().unwrap().set_stage(Stage::Cast, Status::Stale, "");
        assert!(approve(&mut s, Stage::Cast, Caller::Person).unwrap_err().contains("Episodes"));
    });
}

/// I1: a pick changes the animatic's pictures, not the shot list.
#[test]
fn a_pick_only_makes_the_animatic_stale() {
    with_ai_dir("a_pick_only_makes_the_animatic_stale", |dir| {
        let mut s = Session::default();
        project_with_series(&mut s, dir, "Show", "T");
        cast_two(&mut s);
        state(&mut s).series.as_mut().unwrap().locations[0].plate.candidates = vec!["locations/l.png".into()];
        approve_through(&mut s, Stage::Animatic);
        s.execute("drama.pick", json!({"location": "lobby", "candidate": 0})).unwrap();
        let series = on_disk(&mut s);
        for st in [Stage::References, Stage::ShotList, Stage::Voices] {
            assert_eq!(series.stage(st), Status::Approved, "{st:?}");
        }
        assert_eq!(series.stage(Stage::Animatic), Status::Stale);
    });
}

/// I2: a run that is refused before anything is sent leaves the stage as it was.
#[test]
fn a_refused_run_leaves_the_stage_as_it_was() {
    with_ai_dir("a_refused_run_leaves_the_stage_as_it_was", |dir| {
        let mut s = Session::default();
        project_with_series(&mut s, dir, "Show", "T");
        cast_two(&mut s);
        approve_through(&mut s, Stage::References);
        // no AI service is set up: both runs are refused
        assert!(s.execute("drama.splitEpisodes", json!({})).is_err());
        assert!(s.execute("drama.references", json!({"candidates": 1})).is_err());
        let series = on_disk(&mut s);
        assert_eq!(series.stage(Stage::Episodes), Status::Approved);
        assert_eq!(series.stage(Stage::References), Status::Approved);
    });
}

/// I3: a stage left running by a FilmCraft that closed is shown as stopped when the series opens.
#[test]
fn a_stage_left_running_is_stopped_on_open() {
    with_ai_dir("a_stage_left_running_is_stopped_on_open", |dir| {
        let mut s = Session::default();
        let project = project_with_series(&mut s, dir, "Show", "T");
        state(&mut s).series.as_mut().unwrap().set_stage(Stage::Story, Status::Running, "Writing…");
        filmcraft_drama::save_open(&mut s).unwrap();
        let mut t = Session::default();
        t.execute("file.open", json!({"path": project.to_string_lossy()})).unwrap();
        t.execute("drama.open", json!({})).unwrap();
        let v = t.execute("drama.inspect", json!({"part": "stages"})).unwrap();
        assert_eq!(v["stages"][0]["status"], json!("failed"), "{v}");
        assert!(v["stages"][0]["message"].as_str().unwrap().contains("closed"), "{v}");
    });
}

/// I4: an episode whose lines have no voices yet gets no animatic, and nothing is made.
#[test]
fn an_animatic_needs_the_episodes_voices() {
    with_ai_dir("an_animatic_needs_the_episodes_voices", |dir| {
        let mut s = Session::default();
        project_with_series(&mut s, dir, "Show", "T");
        cast_two(&mut s);
        {
            let line = Line { speaker: "mia".into(), text: "Hello there.".into(), ..Line::default() };
            let shot = Shot { number: 1, location: "lobby".into(), seconds: 2.0, lines: vec![line], ..Shot::default() };
            state(&mut s).series.as_mut().unwrap().episodes = vec![Episode {
                number: 1,
                title: "One".into(),
                scenes: vec![Scene { number: 1, shots: vec![shot], ..Scene::default() }],
                ..Episode::default()
            }];
        }
        approve_through(&mut s, Stage::Voices);
        let sequences = s.project.items.len();
        let e = s.execute("drama.animatic", json!({"episode": 1})).unwrap_err().to_string();
        assert!(e.contains("voices for episode 1"), "{e}");
        assert_eq!(s.project.items.len(), sequences, "nothing was made");
    });
}

/// I5: the series' cap is the person's: agents cannot change it.
#[test]
fn agents_cannot_change_the_cap() {
    with_ai_dir("agents_cannot_change_the_cap", |dir| {
        let mut s = Session::default();
        project_with_series(&mut s, dir, "Show", "T");
        for path in ["/cap", "/cap/images", "/cap/used_images"] {
            let e = s.execute("drama.set", json!({"path": path, "value": 999})).unwrap_err().to_string();
            assert!(e.contains("cap"), "{path}: {e}");
        }
        assert_eq!(on_disk(&mut s).cap.images, 40);
    });
}
