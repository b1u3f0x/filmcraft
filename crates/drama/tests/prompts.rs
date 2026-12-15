use filmcraft_drama::prompts::{self, CameraReply, EpisodesReply, StoryReply, parse, render};

const NAMES: [&str; 6] = ["story", "episodes", "cast", "shots", "camera", "acting"];

/// Every placeholder each template uses, with a value.
fn vars() -> Vec<(&'static str, &'static str)> {
    vec![
        ("title", "Second Chances"),
        ("idea", "Two exes meet again at a wedding"),
        ("style", "warm, modern, romantic drama"),
        ("outline", "Mia and Leo meet at a wedding..."),
        ("target_seconds", "90"),
        ("cliffhanger", "yes"),
        ("episode", "Mia sees Leo across the room..."),
        ("characters", "mia: Mia; leo: Leo"),
        ("locations", "lobby: hotel lobby"),
        ("shots", "[]"),
        ("lip_sync_friendly", "yes"),
    ]
}

#[test]
fn render_fills_every_placeholder() {
    for name in NAMES {
        let text = render(name, &vars()).unwrap();
        assert!(!text.contains("{{"), "{name} left a placeholder: {text}");
        assert!(text.len() > 200, "{name} is a real prompt");
    }
    assert!(render("story", &vars()).unwrap().contains("Two exes meet again at a wedding"));
}

#[test]
fn render_refuses_a_missing_value() {
    let err = render("story", &[("title", "T")]).unwrap_err();
    assert!(err.contains("idea"), "names the missing value: {err}");
    assert!(render("nonsense", &vars()).is_err());
}

#[test]
fn parse_accepts_fenced_and_bare_json() {
    let bare = r#"{"title":"T","logline":"L","style":"S","outline":"O"}"#;
    let want = StoryReply { title: "T".into(), logline: "L".into(), style: "S".into(), outline: "O".into() };
    assert_eq!(parse::<StoryReply>(bare).unwrap(), want);
    assert_eq!(parse::<StoryReply>(&format!("Here you go:\n```json\n{bare}\n```\nEnjoy!")).unwrap(), want);
    assert_eq!(parse::<StoryReply>(&format!("Sure! {bare} Hope that helps.")).unwrap(), want);
    let cam = parse::<CameraReply>(r#"{"shots":[{"number":1,"shot_type":"Close","camera":"Static","look_notes":"soft"}]}"#).unwrap();
    assert_eq!(cam.shots[0].number, 1);
}

#[test]
fn parse_error_shows_the_raw_reply() {
    let err = parse::<EpisodesReply>("I cannot do that, but here is a poem about rain.").unwrap_err();
    assert!(err.contains("a poem about rain"), "{err}");
    let err = parse::<EpisodesReply>(r#"{"episodes":"none"}"#).unwrap_err();
    assert!(err.contains(r#""episodes":"none""#), "{err}");
}

#[test]
fn every_template_asks_for_json_and_names_its_shape() {
    let fields: [(&str, &[&str]); 6] = [
        ("story", &["title", "logline", "style", "outline"]),
        ("episodes", &["episodes", "title", "summary", "hook", "text"]),
        (
            "cast",
            &[
                "characters",
                "name",
                "aliases",
                "intro",
                "relationships",
                "to",
                "calls",
                "fixed_look",
                "outfits",
                "look",
                "reason",
                "locations",
                "description",
                "props",
            ],
        ),
        (
            "shots",
            &[
                "scenes",
                "number",
                "title",
                "location",
                "shots",
                "cast",
                "character",
                "outfit",
                "action",
                "lines",
                "speaker",
                "text",
                "emotion",
                "seconds",
                "continues",
            ],
        ),
        ("camera", &["shots", "number", "shot_type", "camera", "look_notes"]),
        ("acting", &["shots", "number", "acting", "character", "notes"]),
    ];
    for (name, names) in fields {
        let text = render(name, &vars()).unwrap();
        assert!(text.contains("JSON"), "{name} asks for JSON");
        for f in names {
            assert!(text.contains(&format!("\"{f}\"")), "{name} names the field \"{f}\"");
        }
    }
}

#[test]
fn shots_template_prefers_non_mouth_framings_when_asked() {
    let mut v = vars();
    let on = render("shots", &v).unwrap();
    assert!(on.contains("over-the-shoulder"), "{on}");
    v.retain(|(k, _)| *k != "lip_sync_friendly");
    v.push(("lip_sync_friendly", "no"));
    assert!(!render("shots", &v).unwrap().contains("over-the-shoulder"));
}

#[test]
fn templates_are_listed() {
    assert_eq!(prompts::NAMES, NAMES);
}
