use filmcraft_drama::model::{Series, Stage, Status};
use filmcraft_drama::store::{self, safe_name};

#[test]
fn new_series_has_spec_defaults() {
    let s = Series::new("T");
    assert_eq!(s.title, "T");
    assert_eq!(s.version, store::VERSION);
    assert_eq!(s.format, "9:16");
    assert_eq!(s.target_seconds, 90);
    assert!(s.cliffhanger);
    assert_eq!(s.language, "en");
    assert_eq!((s.cap.images, s.cap.video_seconds, s.cap.used_images, s.cap.used_video_seconds), (40, 120, 0, 0));
    assert!(s.lip_sync_friendly);
    let stages: Vec<Stage> = s.stages.iter().map(|st| st.stage).collect();
    assert_eq!(stages, Stage::ALL);
    assert_eq!(stages.len(), 7);
    assert!(s.stages.iter().all(|st| st.status == Status::NotStarted));
}

#[test]
fn save_then_load_is_equal() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("Show.drama");
    let mut s = Series::new("Second Chances");
    s.source.idea = "Two exes meet at a wedding".into();
    store::save(&folder, &s).unwrap();
    for sub in ["characters", "locations", "voices"] {
        assert!(folder.join(sub).is_dir(), "{sub} folder");
    }
    assert_eq!(store::load(&folder).unwrap(), s);
}

#[test]
fn a_newer_version_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("Show.drama");
    store::save(&folder, &Series::new("T")).unwrap();
    let path = folder.join("series.json");
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    v["version"] = 2.into();
    std::fs::write(&path, v.to_string()).unwrap();
    let err = store::load(&folder).unwrap_err();
    assert!(err.contains("newer FilmCraft"), "{err}");
}

#[test]
fn a_crash_mid_save_leaves_the_old_file() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("Show.drama");
    let s = Series::new("Kept");
    store::save(&folder, &s).unwrap();
    std::fs::write(folder.join("series.json.tmp"), b"{ half a file").unwrap();
    assert_eq!(store::load(&folder).unwrap(), s);
}

#[test]
fn folder_for_sits_beside_the_project() {
    let p = std::path::Path::new("/work/My Show.fcproj");
    assert_eq!(store::folder_for(p), std::path::Path::new("/work/My Show.drama"));
}

#[test]
fn safe_name_strips_path_characters() {
    assert_eq!(safe_name("a/b:c*?"), "a_b_c__");
    assert_eq!(safe_name(""), "untitled");
}
