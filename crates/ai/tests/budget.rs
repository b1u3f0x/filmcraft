use filmcraft_ai::budget::{Budget, Caller, Work, work_for};

const ONE_IMAGE: Work = Work { images: 1, video_seconds: 0 };

#[test]
fn default_budget_refuses_agents() {
    let mut b = Budget::default();
    let err = b.reserve(Caller::Agent, ONE_IMAGE, 0).unwrap_err();
    assert!(err.contains("0 pictures and 0 s of video left"), "{err}");
    assert!(err.starts_with("over the AI budget for agents:"), "{err}");
    assert_eq!(b, Budget::default());
}

#[test]
fn person_is_never_limited() {
    let mut b = Budget::default();
    let r = b.reserve(Caller::Person, Work { images: 99, video_seconds: 999 }, 0).unwrap();
    assert_eq!(r.0, Work::default());
    b.commit(r);
    assert_eq!(b, Budget::default());
}

#[test]
fn reservations_count_against_the_limit() {
    let mut b = Budget { images: 1, ..Budget::default() };
    let first = b.reserve(Caller::Agent, ONE_IMAGE, 0).unwrap();
    assert!(b.reserve(Caller::Agent, ONE_IMAGE, 0).unwrap_err().contains("0 pictures"));
    b.release(first);
    assert_eq!(b.reserved, Work::default());
    assert!(b.reserve(Caller::Agent, ONE_IMAGE, 0).is_ok());
}

#[test]
fn video_limit_is_checked_too() {
    let mut b = Budget { images: 5, video_seconds: 8, ..Budget::default() };
    let err = b.reserve(Caller::Agent, Work { images: 0, video_seconds: 9 }, 0).unwrap_err();
    assert!(err.contains("5 pictures and 8 s of video left"), "{err}");
}

#[test]
fn commit_moves_to_used() {
    let mut b = Budget { images: 2, video_seconds: 10, ..Budget::default() };
    let r = b.reserve(Caller::Agent, Work { images: 1, video_seconds: 5 }, 0).unwrap();
    assert_eq!(b.reserved, Work { images: 1, video_seconds: 5 });
    b.commit(r);
    assert_eq!(b.reserved, Work::default());
    assert_eq!((b.used_images, b.used_video_seconds), (1, 5));
}

#[test]
fn daily_reset_clears_used_on_a_new_day() {
    let mut b = Budget { images: 1, daily_reset: true, last_reset_day: 10, ..Budget::default() };
    let r = b.reserve(Caller::Agent, ONE_IMAGE, 10).unwrap();
    b.commit(r);
    assert!(b.reserve(Caller::Agent, ONE_IMAGE, 10).is_err());
    assert!(b.reserve(Caller::Agent, ONE_IMAGE, 11).is_ok());
    assert_eq!((b.used_images, b.last_reset_day), (0, 11));
}

#[test]
fn no_daily_reset_when_off() {
    let mut b = Budget { images: 1, used_images: 1, ..Budget::default() };
    assert!(b.reserve(Caller::Agent, ONE_IMAGE, 50).is_err());
}

#[test]
fn corrupt_file_loads_default() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("ai-budget.json");
    assert_eq!(Budget::load(&p), Budget::default());
    std::fs::write(&p, b"{ not json").unwrap();
    assert_eq!(Budget::load(&p), Budget::default());
}

#[test]
fn save_and_load_round_trip_without_leftovers() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("sub").join("ai-budget.json");
    let b = Budget { images: 3, video_seconds: 20, used_images: 1, daily_reset: true, last_reset_day: 7, ..Budget::default() };
    b.save(&p).unwrap();
    b.save(&p).unwrap();
    assert_eq!(Budget::load(&p), b);
    let names: Vec<_> = std::fs::read_dir(p.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names.len(), 1);
}

#[test]
fn work_for_tools() {
    assert_eq!(work_for("generate-image", None), ONE_IMAGE);
    assert_eq!(work_for("generate-video", None), Work { images: 0, video_seconds: 5 });
    assert_eq!(work_for("animate-picture", Some(8)), Work { images: 0, video_seconds: 8 });
}

#[test]
fn stale_reservations_are_dropped_on_load() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("ai-budget.json");
    let mut b = Budget { images: 2, video_seconds: 10, ..Budget::default() };
    let _held = b.reserve(Caller::Agent, Work { images: 2, video_seconds: 10 }, 0).unwrap();
    assert!(b.reserve(Caller::Agent, ONE_IMAGE, 0).is_err());
    b.save(&p).unwrap();
    let mut loaded = Budget::load(&p);
    assert_eq!(loaded.reserved, Work::default());
    assert!(loaded.reserve(Caller::Agent, Work { images: 2, video_seconds: 10 }, 0).is_ok());
}
