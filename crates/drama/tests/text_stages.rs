//! Stages 1–3: Story, Episodes, Cast, with a fake text model.

mod common;

use std::sync::atomic::Ordering;

use common::*;
use filmcraft_drama::model::{Stage, Status};
use filmcraft_drama::{state, store};
use filmcraft_engine::Session;
use serde_json::json;

fn words(n: usize, w: &str) -> String {
    vec![w; n].join(" ")
}

fn episodes_reply(hook_first: &str) -> String {
    json!({"episodes": [
        {"title": "The Wedding", "summary": "They meet.", "hook": hook_first, "text": words(200, "story")},
        {"title": "The Truth", "summary": "It ends.", "hook": "", "text": words(200, "story")},
    ]})
    .to_string()
}

fn cast_reply() -> String {
    json!({
        "characters": [
            {"name": "Mia", "fixed_look": "late 20s, dark bob", "outfits": [{"name": "wedding", "look": "green dress", "reason": "the wedding"}],
             "relationships": [{"to": "Leo", "calls": "Leo"}]},
            {"name": "Mia", "fixed_look": "a second Mia, 60s", "outfits": []},
            {"name": "Leo / Jr.", "fixed_look": "30, beard"},
        ],
        "locations": [{"name": "Hotel Lobby", "description": "marble, evening"}],
        "props": [{"name": "Ring", "description": "gold"}],
    })
    .to_string()
}

fn series_on_disk(s: &mut Session) -> filmcraft_drama::model::Series {
    let folder = state(s).folder.clone().unwrap();
    store::load(&folder).unwrap()
}

#[test]
fn a_pasted_script_needs_no_model() {
    with_ai_dir("a_pasted_script_needs_no_model", |dir| {
        let mut s = Session::default();
        setup_ai(&mut s);
        project_with_series(&mut s, dir, "Show", "T");
        let v = s.execute("drama.story", json!({"script": "INT. LOBBY - NIGHT\nMia: You came."})).unwrap();
        assert_eq!(v["status"], json!("ready"), "{v}");
        let series = series_on_disk(&mut s);
        assert_eq!(series.source.outline, "INT. LOBBY - NIGHT\nMia: You came.");
        assert_eq!(series.stage(Stage::Story), Status::Ready);
        assert_eq!(TEXT_SUBMITS.load(Ordering::SeqCst), 0);
    });
}

#[test]
fn an_idea_becomes_an_outline() {
    with_ai_dir("an_idea_becomes_an_outline", |dir| {
        let mut s = Session::default();
        setup_ai(&mut s);
        project_with_series(&mut s, dir, "Show", "Second Chances");
        script(
            "story",
            &[r#"Sure! ```json
{"title":"Other","logline":"Exes, one wedding.","style":"warm modern","outline":"Mia sees Leo at her sister's wedding."}
```"#],
        );
        let v = s.execute("drama.story", json!({"idea": "Exes meet at a wedding", "wait": true})).unwrap();
        assert_eq!(v, json!({"stage": "story", "status": "ready", "message": ""}));
        let series = series_on_disk(&mut s);
        assert_eq!(series.source.idea, "Exes meet at a wedding");
        assert_eq!(series.source.outline, "Mia sees Leo at her sister's wedding.");
        assert_eq!(series.logline, "Exes, one wedding.");
        assert_eq!(series.title, "Second Chances", "the person's title is kept");
        assert!(prompts()[0].contains("Exes meet at a wedding"));
    });
}

#[test]
fn episodes_need_the_story_approved() {
    with_ai_dir("episodes_need_the_story_approved", |dir| {
        let mut s = Session::default();
        setup_ai(&mut s);
        project_with_series(&mut s, dir, "Show", "T");
        let e = s.execute("drama.splitEpisodes", json!({})).unwrap_err().to_string();
        assert!(e.contains("Approve Story first"), "{e}");
        assert_eq!(TEXT_SUBMITS.load(Ordering::SeqCst), 0);
    });
}

#[test]
fn a_bad_reply_is_retried_once_then_fails_with_the_raw_text() {
    with_ai_dir("a_bad_reply_is_retried_once_then_fails_with_the_raw_text", |dir| {
        let mut s = Session::default();
        setup_ai(&mut s);
        project_with_series(&mut s, dir, "Show", "T");
        s.execute("drama.story", json!({"script": "A whole story."})).unwrap();
        approve_through(&mut s, Stage::Story);
        script("episodes", &["Here is a poem about rain.", "Still a poem, sorry."]);
        let v = s.execute("drama.splitEpisodes", json!({"wait": true})).unwrap();
        assert_eq!(v["status"], json!("failed"), "{v}");
        assert!(v["message"].as_str().unwrap().contains("Still a poem, sorry."), "{v}");
        assert_eq!(TEXT_SUBMITS.load(Ordering::SeqCst), 2, "one retry");
        assert!(prompts()[1].contains("could not be used"), "the retry says what was wrong");
        let series = series_on_disk(&mut s);
        assert!(series.episodes.is_empty(), "nothing saved");
        assert_eq!(series.stage(Stage::Episodes), Status::Failed);
    });
}

#[test]
fn episodes_are_saved_with_hooks() {
    with_ai_dir("episodes_are_saved_with_hooks", |dir| {
        let mut s = Session::default();
        setup_ai(&mut s);
        project_with_series(&mut s, dir, "Show", "T");
        s.execute("drama.story", json!({"script": "A whole story."})).unwrap();
        approve_through(&mut s, Stage::Story);
        // the first reply misses the first episode's hook (cliffhangers are on): retried
        script("episodes", &[&episodes_reply(""), &episodes_reply("Leo has a secret.")]);
        let v = s.execute("drama.splitEpisodes", json!({"wait": true})).unwrap();
        assert_eq!(v["status"], json!("ready"), "{v}");
        let series = series_on_disk(&mut s);
        assert_eq!(series.episodes.iter().map(|e| e.number).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(series.episodes[0].hook, "Leo has a secret.");
        assert_eq!(TEXT_SUBMITS.load(Ordering::SeqCst), 2);
    });
}

#[test]
fn episodes_far_off_the_target_length_are_refused() {
    with_ai_dir("episodes_far_off_the_target_length_are_refused", |dir| {
        let mut s = Session::default();
        setup_ai(&mut s);
        project_with_series(&mut s, dir, "Show", "T");
        s.execute("drama.story", json!({"script": "A whole story."})).unwrap();
        approve_through(&mut s, Stage::Story);
        let tiny =
            json!({"episodes": [{"title": "A", "summary": "", "hook": "h", "text": "Too short."}, {"title": "B", "summary": "", "hook": "", "text": "Also."}]});
        script("episodes", &[&tiny.to_string()]);
        let v = s.execute("drama.splitEpisodes", json!({"wait": true})).unwrap();
        assert_eq!(v["status"], json!("failed"), "{v}");
        assert!(v["message"].as_str().unwrap().contains("words"), "{v}");
    });
}

#[test]
fn cast_ids_are_unique_and_safe() {
    with_ai_dir("cast_ids_are_unique_and_safe", |dir| {
        let mut s = Session::default();
        setup_ai(&mut s);
        project_with_series(&mut s, dir, "Show", "T");
        s.execute("drama.story", json!({"script": "A whole story."})).unwrap();
        script("episodes", &[&episodes_reply("hook")]);
        approve_through(&mut s, Stage::Story);
        s.execute("drama.splitEpisodes", json!({"wait": true})).unwrap();
        approve_through(&mut s, Stage::Episodes);
        script("cast", &[&cast_reply()]);
        let v = s.execute("drama.extractCast", json!({"wait": true})).unwrap();
        assert_eq!(v["status"], json!("ready"), "{v}");
        let series = series_on_disk(&mut s);
        let ids: Vec<&str> = series.characters.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["mia", "mia-2", "leo-_-jr"]);
        assert_eq!(series.characters[0].relationships[0].to, "leo-_-jr", "relationships name ids");
        assert_eq!(series.characters[1].outfits[0].name, "default", "every character has an outfit");
        assert!(series.characters.iter().all(|c| !c.voice.voice.is_empty()), "every character has a voice");
        assert_eq!(series.locations[0].id, "hotel-lobby");
        assert_eq!(series.props[0].id, "ring");
    });
}

#[test]
fn a_result_goes_to_the_series_it_was_started_for() {
    with_ai_dir("a_result_goes_to_the_series_it_was_started_for", |dir| {
        let mut s = Session::default();
        setup_ai(&mut s);
        let first = project_with_series(&mut s, dir, "First", "First");
        script("story", &[r#"{"title":"","logline":"","style":"","outline":"The first outline."}"#]);
        HOLD.store(true, Ordering::SeqCst);
        s.execute("drama.story", json!({"idea": "an idea"})).unwrap();
        s.execute("file.newProject", json!({})).unwrap();
        let second = project_with_series(&mut s, dir, "Second", "Second");
        HOLD.store(false, Ordering::SeqCst);
        settle(&mut s);
        assert_eq!(store::load(&store::folder_for(&first)).unwrap().source.outline, "The first outline.");
        let other = store::load(&store::folder_for(&second)).unwrap();
        assert!(other.source.outline.is_empty(), "the open series is untouched");
        assert_eq!(state(&mut s).series.as_ref().unwrap().title, "Second");
    });
}
