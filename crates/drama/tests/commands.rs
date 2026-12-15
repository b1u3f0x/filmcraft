//! The series state, the stage gates and drama.new/open/inspect/set/approve. No AI is used here.

use std::path::{Path, PathBuf};

use filmcraft_ai::Caller;
use filmcraft_drama::model::{Series, Stage, Status};
use filmcraft_drama::{approve, can_run, mark_changed, state, store};
use filmcraft_engine::Session;
use serde_json::{Value, json};

fn session() -> Session {
    filmcraft_drama::install();
    Session::default()
}

fn save_project(s: &mut Session, dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(format!("{name}.fcproj"));
    s.execute("file.saveAs", json!({"path": path.to_string_lossy()})).unwrap();
    path
}

fn err(r: filmcraft_engine::Result<Value>) -> String {
    r.unwrap_err().to_string()
}

#[test]
fn new_refuses_an_unsaved_project() {
    let mut s = session();
    let e = err(s.execute("drama.new", json!({"title": "T"})));
    assert!(e.contains("Save the project first"), "{e}");
}

#[test]
fn new_writes_the_folder_beside_the_project() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session();
    let project = save_project(&mut s, dir.path(), "Show");
    let v = s.execute("drama.new", json!({"title": "Second Chances", "idea": "Exes meet at a wedding"})).unwrap();
    let folder = store::folder_for(&project);
    assert_eq!(v["folder"], json!(folder.to_string_lossy()));
    let saved = store::load(&folder).unwrap();
    assert_eq!(saved.title, "Second Chances");
    assert_eq!(saved.source.idea, "Exes meet at a wedding");
    let e = err(s.execute("drama.new", json!({"title": "Again"})));
    assert!(e.contains("already has a series"), "{e}");
}

#[test]
fn can_run_needs_the_previous_stage_approved() {
    let mut series = Series::new("T");
    assert!(can_run(&series, Stage::Story).is_ok());
    let e = can_run(&series, Stage::Episodes).unwrap_err();
    assert!(e.contains("Story"), "{e}");
    series.set_stage(Stage::Story, Status::Approved, "");
    assert!(can_run(&series, Stage::Episodes).is_ok());
    assert!(can_run(&series, Stage::Cast).is_err());
}

#[test]
fn agents_cannot_approve() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session();
    save_project(&mut s, dir.path(), "Show");
    s.execute("drama.new", json!({"title": "T"})).unwrap();
    state(&mut s).series.as_mut().unwrap().set_stage(Stage::Story, Status::Ready, "");
    let e = err(s.execute("drama.approve", json!({"stage": "story"})));
    assert!(e.contains("Approving is yours"), "{e}");
    assert_eq!(approve(&mut s, Stage::Story, Caller::Agent).unwrap_err(), "Approving is yours: press Approve in Drama Studio");
}

#[test]
fn person_approval_opens_the_next_stage() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session();
    let project = save_project(&mut s, dir.path(), "Show");
    s.execute("drama.new", json!({"title": "T"})).unwrap();
    let e = approve(&mut s, Stage::Story, Caller::Person).unwrap_err();
    assert!(e.contains("not ready"), "only a ready stage is approved: {e}");
    state(&mut s).series.as_mut().unwrap().set_stage(Stage::Story, Status::Ready, "");
    approve(&mut s, Stage::Story, Caller::Person).unwrap();
    let saved = store::load(&store::folder_for(&project)).unwrap();
    assert_eq!(saved.stage(Stage::Story), Status::Approved, "saved at once");
    assert!(can_run(&saved, Stage::Episodes).is_ok());
}

#[test]
fn set_edits_a_field_and_marks_later_stages_stale() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session();
    let project = save_project(&mut s, dir.path(), "Show");
    s.execute("drama.new", json!({"title": "T"})).unwrap();
    {
        let series = state(&mut s).series.as_mut().unwrap();
        for st in [Stage::Story, Stage::Episodes, Stage::Cast] {
            series.set_stage(st, Status::Approved, "");
        }
        series.set_stage(Stage::References, Status::Ready, "");
    }
    s.execute("drama.set", json!({"path": "/source/outline", "value": "A new outline"})).unwrap();
    let saved = store::load(&store::folder_for(&project)).unwrap();
    assert_eq!(saved.source.outline, "A new outline");
    assert_eq!(saved.stage(Stage::Story), Status::Approved, "the edited stage itself keeps its approval");
    for st in [Stage::Episodes, Stage::Cast, Stage::References] {
        assert_eq!(saved.stage(st), Status::Stale, "{st:?}");
    }
    assert_eq!(saved.stage(Stage::ShotList), Status::NotStarted, "a stage that never ran stays not started");
    let e = err(s.execute("drama.set", json!({"path": "/target_seconds", "value": "ninety"})));
    assert!(e.contains("target_seconds"), "a wrong type is refused: {e}");
}

#[test]
fn set_refuses_version_stages_and_other_languages() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session();
    save_project(&mut s, dir.path(), "Show");
    s.execute("drama.new", json!({"title": "T"})).unwrap();
    for path in ["/version", "/stages", "/stages/0/status"] {
        assert!(s.execute("drama.set", json!({"path": path, "value": 1})).is_err(), "{path}");
    }
    let e = err(s.execute("drama.set", json!({"path": "/language", "value": "fr"})));
    assert!(e.contains("Only English voices for now"), "{e}");
}

#[test]
fn mark_changed_leaves_earlier_stages() {
    let mut series = Series::new("T");
    for st in Stage::ALL {
        series.set_stage(st, Status::Approved, "");
    }
    mark_changed(&mut series, Stage::ShotList);
    assert_eq!(series.stage(Stage::References), Status::Approved);
    assert_eq!(series.stage(Stage::ShotList), Status::Approved);
    assert_eq!(series.stage(Stage::Voices), Status::Stale);
    assert_eq!(series.stage(Stage::Animatic), Status::Stale);
}

#[test]
fn opening_another_project_drops_the_open_series() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session();
    save_project(&mut s, dir.path(), "Show");
    s.execute("drama.new", json!({"title": "T"})).unwrap();
    assert_eq!(s.execute("drama.inspect", json!({"part": "series"})).unwrap()["title"], json!("T"));
    s.execute("file.newProject", json!({})).unwrap();
    let e = err(s.execute("drama.inspect", json!({})));
    assert!(e.contains("No drama series is open"), "{e}");
}

#[test]
fn open_loads_the_series_beside_the_project() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session();
    let project = save_project(&mut s, dir.path(), "Show");
    s.execute("drama.new", json!({"title": "Kept"})).unwrap();
    let mut t = session();
    t.execute("file.open", json!({"path": project.to_string_lossy()})).unwrap();
    t.execute("drama.open", json!({})).unwrap();
    let v = t.execute("drama.inspect", json!({"part": "stages"})).unwrap();
    assert_eq!(v["stages"].as_array().unwrap().len(), 7);
    assert_eq!(v["stages"][0], json!({"stage": "story", "status": "notStarted", "message": ""}));
}
