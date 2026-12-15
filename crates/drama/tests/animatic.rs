//! Stage 7, Animatic, and the golden two-scene run from a script to a sequence.

mod common;

use std::path::Path;

use common::*;
use filmcraft_drama::model::{Episode, Scene, Shot, Stage};
use filmcraft_drama::{state, store};
use filmcraft_engine::Session;
use filmcraft_engine::project::ItemId;
use serde_json::json;

const TICKS: f64 = 254_016_000_000.0;
const FRAME: i64 = 254_016_000_000 / 30;

fn fixture(name: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/two_scenes").join(name)).unwrap()
}

fn on_disk(s: &mut Session) -> filmcraft_drama::model::Series {
    store::load(&state(s).folder.clone().unwrap()).unwrap()
}

/// Runs a stage command, waits, checks it is ready and approves it as the person.
fn stage(s: &mut Session, cmd: &str, p: serde_json::Value, st: Stage) {
    let v = s.execute(cmd, p).unwrap();
    assert_eq!(v["status"], json!("ready"), "{cmd}: {v}");
    filmcraft_drama::approve(s, st, filmcraft_ai::Caller::Person).unwrap();
}

/// The fixture from its script to approved voices; the lobby has a chosen plate.
fn golden_series(s: &mut Session, dir: &Path) {
    setup_ai(s);
    project_with_series(s, dir, "Show", "Two Scenes");
    stage(s, "drama.story", json!({"script": fixture("script.txt")}), Stage::Story);
    script("episodes", &[&fixture("episodes.json")]);
    stage(s, "drama.splitEpisodes", json!({"wait": true}), Stage::Episodes);
    script("cast", &[&fixture("cast.json")]);
    stage(s, "drama.extractCast", json!({"wait": true}), Stage::Cast);
    let folder = state(s).folder.clone().unwrap();
    std::fs::create_dir_all(folder.join("locations")).unwrap();
    std::fs::write(folder.join("locations/lobby.png"), png()).unwrap();
    {
        let lobby = &mut state(s).series.as_mut().unwrap().locations[0];
        lobby.plate.candidates.push("locations/lobby.png".into());
        lobby.plate.chosen = Some(0);
    }
    approve_through(s, Stage::References);
    script("shots", &[&fixture("shots.json")]);
    script("camera", &[&fixture("camera.json")]);
    script("acting", &[&fixture("acting.json")]);
    stage(s, "drama.shotList", json!({"episode": 1, "wait": true}), Stage::ShotList);
    stage(s, "drama.voices", json!({"episode": 1, "wait": true}), Stage::Voices);
}

fn item_name(s: &Session, id: ItemId) -> String {
    s.project.items.get(&id).map(|i| i.name.clone()).unwrap_or_default()
}

#[test]
fn golden_two_scene_animatic() {
    with_ai_dir("golden_two_scene_animatic", |dir| {
        let mut s = Session::default();
        golden_series(&mut s, dir);
        let v = s.execute("drama.animatic", json!({"episode": 1})).unwrap();
        let seq_id = ItemId(v["sequence"].as_u64().unwrap());
        assert_eq!(v["name"], json!("The Lobby v1"));
        let series = on_disk(&mut s);
        assert_eq!(series.episodes[0].sequences, [seq_id.0]);
        let shots: Vec<Shot> = series.episodes[0].scenes.iter().flat_map(|sc| sc.shots.clone()).collect();

        let q = s.project.sequence(seq_id).unwrap();
        assert_eq!((q.settings.width, q.settings.height), (1080, 1920));
        let v1 = &q.video_tracks[0].items;
        assert_eq!(v1.len(), 5);
        let mut t = 0i64;
        for (clip, shot) in v1.iter().zip(&shots) {
            assert_eq!(clip.start.0, t, "shots follow each other");
            assert_eq!(clip.duration.0, (f64::from(shot.seconds) * 30.0).round() as i64 * FRAME, "whole frames at 30 fps");
            t += clip.duration.0;
        }
        assert_eq!(item_name(&s, v1[0].item), "lobby.png", "the lobby plate");
        assert!(item_name(&s, v1[3].item).contains("Black"), "the cafe has no plate and Mia no reference: {}", item_name(&s, v1[3].item));

        let a1 = &q.audio_tracks[0].items;
        assert_eq!(a1.len(), 5, "six lines, one empty");
        let caps = &q.caption_tracks[0].captions;
        let texts: Vec<&str> = caps.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts, ["You came.", "I almost didn't.", "Why now, Leo?", "Because I \"never\" stopped.", "Don't 😀."]);
        for (cap, clip) in caps.iter().zip(a1) {
            assert_eq!(cap.start, clip.start, "{}", cap.text);
            assert!((cap.duration.0 - clip.duration.0).abs() <= (TICKS / 30.0) as i64, "{}", cap.text);
        }
        // the first line starts 0.25 s (8 frames) into shot 2
        assert_eq!(a1[0].start.0, v1[1].start.0 + 8 * FRAME);
        // the two lines of shot 5 follow each other
        assert!(a1[4].start.0 >= a1[3].start.0 + a1[3].duration.0);
        let names: Vec<&str> = q.markers.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["Shot 1.1", "Shot 1.2", "Shot 1.3", "Shot 2.4", "Shot 2.5"]);
        assert_eq!(q.markers[1].comment, "Leo walks in.");
        assert_eq!(q.markers[3].start, v1[3].start);
    });
}

#[test]
fn rerun_makes_v2_and_keeps_v1() {
    with_ai_dir("rerun_makes_v2_and_keeps_v1", |dir| {
        let mut s = Session::default();
        golden_series(&mut s, dir);
        let v1 = ItemId(s.execute("drama.animatic", json!({"episode": 1})).unwrap()["sequence"].as_u64().unwrap());
        let clip = s.project.sequence(v1).unwrap().video_tracks[0].items[0].id;
        s.execute("sequence.open", json!({"item": v1.0})).unwrap();
        let full = s.project.sequence(v1).unwrap().video_tracks[0].items[0].duration;
        s.execute("timeline.trim", json!({"clip": clip.0, "edge": "out", "mode": "regular", "deltaFrames": -10})).unwrap();
        let before = s.project.sequence(v1).unwrap().clone();
        assert!(before.video_tracks[0].items[0].duration < full, "v1 was edited");
        let v = s.execute("drama.animatic", json!({"episode": 1})).unwrap();
        assert_eq!(v["name"], json!("The Lobby v2"));
        let v2 = ItemId(v["sequence"].as_u64().unwrap());
        assert_ne!(v1, v2);
        assert_eq!(s.project.sequence(v1).unwrap(), &before, "v1 is untouched");
        assert_eq!(on_disk(&mut s).episodes[0].sequences, [v1.0, v2.0]);
    });
}

#[test]
fn missing_pictures_fall_back() {
    with_ai_dir("missing_pictures_fall_back", |dir| {
        let mut s = Session::default();
        project_with_series(&mut s, dir, "Show", "T");
        cast_two(&mut s);
        let folder = state(&mut s).folder.clone().unwrap();
        std::fs::create_dir_all(folder.join("characters/leo")).unwrap();
        std::fs::write(folder.join("characters/leo/leo.png"), png()).unwrap();
        {
            let series = state(&mut s).series.as_mut().unwrap();
            let suit = &mut series.characters[1].outfits[0].reference;
            suit.candidates.push("characters/leo/leo.png".into());
            suit.chosen = Some(0);
            let cast = |c: &str, o: &str| vec![filmcraft_drama::model::ShotCast { character: c.into(), outfit: o.into(), acting: String::new() }];
            let shots = vec![
                Shot { number: 1, location: "lobby".into(), cast: cast("leo", "suit"), seconds: 2.0, ..Shot::default() },
                Shot { number: 2, location: "lobby".into(), cast: cast("mia", "office"), seconds: 2.0, ..Shot::default() },
            ];
            series.episodes = vec![Episode {
                number: 1,
                title: "One".into(),
                scenes: vec![Scene { number: 1, location: "lobby".into(), shots, ..Scene::default() }],
                ..Episode::default()
            }];
        }
        approve_through(&mut s, Stage::Voices);
        let v = s.execute("drama.animatic", json!({"episode": 1})).unwrap();
        let q = s.project.sequence(ItemId(v["sequence"].as_u64().unwrap())).unwrap();
        let v1 = &q.video_tracks[0].items;
        assert_eq!(v1.len(), 2);
        assert_eq!(item_name(&s, v1[0].item), "leo.png", "no plate: the first cast member's reference");
        assert!(item_name(&s, v1[1].item).contains("Black"), "no plate, no reference: black video");
        assert!(q.audio_tracks.iter().all(|t| t.items.is_empty()));
    });
}

#[test]
fn animatic_needs_voices_approved() {
    with_ai_dir("animatic_needs_voices_approved", |dir| {
        let mut s = Session::default();
        project_with_series(&mut s, dir, "Show", "T");
        let e = s.execute("drama.animatic", json!({"episode": 1})).unwrap_err().to_string();
        assert!(e.contains("Approve Voices first"), "{e}");
    });
}
