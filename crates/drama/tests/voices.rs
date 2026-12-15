//! Stage 6, Voices: every line spoken with the built-in voices (nothing is ever downloaded here).

mod common;

use common::*;
use filmcraft_drama::model::{Episode, Line, Scene, Shot, Stage, Status};
use filmcraft_drama::{state, store};
use filmcraft_engine::Session;
use serde_json::json;

fn on_disk(s: &mut Session) -> filmcraft_drama::model::Series {
    store::load(&state(s).folder.clone().unwrap()).unwrap()
}

fn line(speaker: &str, text: &str) -> Line {
    Line { speaker: speaker.into(), text: text.into(), emotion: "quiet".into(), ..Line::default() }
}

/// One episode, one scene, two shots, Shot List approved.
fn ready_for_voices(s: &mut Session, dir: &std::path::Path, lines: Vec<Vec<Line>>) {
    project_with_series(s, dir, "Show", "T");
    cast_two(s);
    let shots = lines.into_iter().enumerate().map(|(i, lines)| Shot { number: i as u32 + 1, seconds: 3.0, lines, ..Shot::default() }).collect();
    state(s).series.as_mut().unwrap().episodes = vec![Episode {
        number: 1,
        title: "One".into(),
        scenes: vec![Scene { number: 1, location: "lobby".into(), shots, ..Scene::default() }],
        ..Episode::default()
    }];
    approve_through(s, Stage::ShotList);
}

#[test]
fn each_line_gets_a_voice_file_and_length() {
    with_ai_dir("each_line_gets_a_voice_file_and_length", |dir| {
        let mut s = Session::default();
        ready_for_voices(&mut s, dir, vec![vec![line("mia", "You came."), line("leo", "I did.")], vec![line("leo", "Hello.")]]);
        let v = s.execute("drama.voices", json!({"episode": 1, "wait": true})).unwrap();
        assert_eq!(v["status"], json!("ready"), "{v}");
        let series = on_disk(&mut s);
        let folder = state(&mut s).folder.clone().unwrap();
        let shots = &series.episodes[0].scenes[0].shots;
        assert_eq!(shots[0].lines[0].voice_file.as_deref(), Some(std::path::Path::new("voices/e1-s1-sh1-l1.wav")));
        assert_eq!(shots[0].lines[1].voice_file.as_deref(), Some(std::path::Path::new("voices/e1-s1-sh1-l2.wav")));
        assert_eq!(shots[1].lines[0].voice_file.as_deref(), Some(std::path::Path::new("voices/e1-s1-sh2-l1.wav")));
        for l in shots.iter().flat_map(|sh| &sh.lines) {
            assert!(folder.join(l.voice_file.as_ref().unwrap()).exists());
            let secs = l.voice_seconds.unwrap();
            assert!(secs > 0.2 && secs < 5.0, "{secs}");
            assert_eq!(l.emotion, "quiet", "emotion is kept");
        }
        assert_eq!(series.stage(Stage::Voices), Status::Ready);
        assert!(s.jobs.iter().any(|j| j.label.contains("Voices")), "it runs as an engine job");
    });
}

#[test]
fn empty_lines_get_no_voice() {
    with_ai_dir("empty_lines_get_no_voice", |dir| {
        let mut s = Session::default();
        ready_for_voices(&mut s, dir, vec![vec![line("mia", "   "), line("leo", "Yes.")]]);
        s.execute("drama.voices", json!({"episode": 1, "wait": true})).unwrap();
        let series = on_disk(&mut s);
        let lines = &series.episodes[0].scenes[0].shots[0].lines;
        assert_eq!((lines[0].voice_file.clone(), lines[0].voice_seconds), (None, None));
        assert!(lines[1].voice_file.is_some());
    });
}

#[test]
fn a_long_line_lengthens_its_shot() {
    with_ai_dir("a_long_line_lengthens_its_shot", |dir| {
        let mut s = Session::default();
        let long = "I waited at the station for three hours, and every train that came in I thought it would be you, and it never was. ".repeat(2);
        ready_for_voices(&mut s, dir, vec![vec![line("mia", &long)], vec![line("leo", "Oh.")]]);
        s.execute("drama.voices", json!({"episode": 1, "wait": true})).unwrap();
        let series = on_disk(&mut s);
        let shots = &series.episodes[0].scenes[0].shots;
        let voice = shots[0].lines[0].voice_seconds.unwrap();
        assert!(voice > 3.0, "{voice}");
        assert!((shots[0].seconds - (voice + 0.3 + 0.5)).abs() < 0.01, "{} vs {voice}", shots[0].seconds);
        assert_eq!(shots[1].seconds, 3.0, "a short line keeps the shot's length");
    });
}

#[test]
fn odd_text_makes_safe_files() {
    with_ai_dir("odd_text_makes_safe_files", |dir| {
        let mut s = Session::default();
        let odd = format!("\"Wait\" — she said: <no> / \\ * ? | 😀 {}", "a".repeat(500));
        ready_for_voices(&mut s, dir, vec![vec![line("mia", &odd)]]);
        let v = s.execute("drama.voices", json!({"episode": 1, "wait": true})).unwrap();
        assert_eq!(v["status"], json!("ready"), "{v}");
        let files: Vec<String> = std::fs::read_dir(state(&mut s).folder.clone().unwrap().join("voices"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(files, ["e1-s1-sh1-l1.wav"]);
    });
}

#[test]
fn missing_natural_voices_are_reported_not_downloaded() {
    with_ai_dir("missing_natural_voices_are_reported_not_downloaded", |dir| {
        let mut s = Session::default();
        ready_for_voices(&mut s, dir, vec![vec![line("mia", "Hi.")]]);
        state(&mut s).series.as_mut().unwrap().characters[0].voice.voice = "kokoro-heart".into();
        let e = s.execute("drama.voices", json!({"episode": 1})).unwrap_err().to_string();
        assert!(e.contains("download: true") || e.contains("cannot use natural voices"), "{e}");
        assert!(!state(&mut s).folder.clone().unwrap().join("voices").join("e1-s1-sh1-l1.wav").exists());
        assert_eq!(on_disk(&mut s).stage(Stage::Voices), Status::NotStarted);
    });
}

#[test]
fn voices_need_the_shot_list_approved() {
    with_ai_dir("voices_need_the_shot_list_approved", |dir| {
        let mut s = Session::default();
        project_with_series(&mut s, dir, "Show", "T");
        let e = s.execute("drama.voices", json!({"episode": 1})).unwrap_err().to_string();
        assert!(e.contains("Approve Shot"), "{e}");
    });
}
