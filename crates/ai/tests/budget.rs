use filmcraft_ai::budget::{Budget, Caller, Work, work_for};
use std::path::Path;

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
    assert_eq!(r.work, Work::default());
    b.commit(r);
    assert_eq!(b, Budget::default());
}

#[test]
fn reservations_count_against_the_limit() {
    let mut b = Budget { images: 1, ..Budget::default() };
    let first = b.reserve(Caller::Agent, ONE_IMAGE, 0).unwrap();
    assert!(b.reserve(Caller::Agent, ONE_IMAGE, 0).unwrap_err().contains("0 pictures"));
    // nothing was sent: the work is given back
    b.release(first);
    assert_eq!(b.used_images, 0);
    assert!(b.reserve(Caller::Agent, ONE_IMAGE, 0).is_ok());
}

#[test]
fn video_limit_is_checked_too() {
    let mut b = Budget { images: 5, video_seconds: 8, ..Budget::default() };
    let err = b.reserve(Caller::Agent, Work { images: 0, video_seconds: 9 }, 0).unwrap_err();
    assert!(err.contains("5 pictures and 8 s of video left"), "{err}");
}

#[test]
fn reserve_charges_used_at_once_and_commit_keeps_it() {
    let mut b = Budget { images: 2, video_seconds: 10, ..Budget::default() };
    let r = b.reserve(Caller::Agent, Work { images: 1, video_seconds: 5 }, 0).unwrap();
    assert_eq!((b.used_images, b.used_video_seconds), (1, 5));
    b.commit(r);
    assert_eq!((b.used_images, b.used_video_seconds), (1, 5));
}

#[test]
fn release_after_a_reset_gives_nothing_back_twice() {
    let mut b = Budget { images: 2, daily_reset: true, last_reset_day: 3, ..Budget::default() };
    let r = b.reserve(Caller::Agent, ONE_IMAGE, 3).unwrap();
    let _next_day = b.reserve(Caller::Agent, ONE_IMAGE, 4).unwrap();
    assert_eq!((b.used_images, b.last_reset_day), (1, 4));
    b.release(r);
    assert_eq!(b.used_images, 1, "the reset already cleared the first job's work");
}

#[test]
fn daily_reset_clears_used_on_a_new_day() {
    let mut b = Budget { images: 1, daily_reset: true, last_reset_day: 10, ..Budget::default() };
    let r = b.reserve(Caller::Agent, ONE_IMAGE, 10).unwrap();
    b.commit(r);
    assert!(b.reserve(Caller::Agent, ONE_IMAGE, 10).is_err());
    assert!(b.reserve(Caller::Agent, ONE_IMAGE, 11).is_ok());
    // the new day cleared yesterday's picture and charged this one
    assert_eq!((b.used_images, b.last_reset_day), (1, 11));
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

fn limits(p: &Path, images: u32, video_seconds: u32) {
    Budget::update(p, |b| {
        b.images = images;
        b.video_seconds = video_seconds;
    })
    .unwrap();
}

/// A process that exits with a job in flight leaves its work counted (the safe side): a budget
/// loaded afresh sees it.
#[test]
fn agent_reserve_persists_used_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("ai-budget.json");
    limits(&p, 2, 10);
    let (_held, saved) = Budget::reserve_at(&p, Caller::Agent, Work { images: 2, video_seconds: 10 }, 0).unwrap();
    assert_eq!(saved.map(|b| (b.used_images, b.used_video_seconds)), Some((2, 10)));
    let mut fresh = Budget::load(&p);
    assert_eq!((fresh.used_images, fresh.used_video_seconds), (2, 10));
    assert!(fresh.reserve(Caller::Agent, ONE_IMAGE, 0).is_err());
    assert!(Budget::reserve_at(&p, Caller::Agent, ONE_IMAGE, 0).is_err());
}

#[test]
fn release_at_refunds_work_that_was_not_sent() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("ai-budget.json");
    limits(&p, 1, 0);
    let (r, _) = Budget::reserve_at(&p, Caller::Agent, ONE_IMAGE, 0).unwrap();
    assert_eq!(Budget::load(&p).used_images, 1);
    let saved = Budget::release_at(&p, r).unwrap();
    assert_eq!(saved.map(|b| b.used_images), Some(0));
    assert_eq!(Budget::load(&p).used_images, 0);
    assert!(Budget::reserve_at(&p, Caller::Agent, ONE_IMAGE, 0).is_ok());
}

/// The person is never limited and never touches the file.
#[test]
fn person_reserve_at_writes_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("ai-budget.json");
    let (r, saved) = Budget::reserve_at(&p, Caller::Person, ONE_IMAGE, 0).unwrap();
    assert_eq!((r.work, saved), (Work::default(), None));
    assert!(Budget::release_at(&p, r).unwrap().is_none());
    assert!(!p.exists());
}

/// Two handles on one file (two processes: the window and the CLI) cannot jointly pass the limit,
/// and neither overwrites the other's spending.
#[test]
fn two_handles_on_one_file_cannot_exceed_the_limit() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("ai-budget.json");
    limits(&p, 1, 0);
    // each "process" loaded the budget before either spent: both copies say one picture is left
    let (window, cli) = (Budget::load(&p), Budget::load(&p));
    assert_eq!((window.left(), cli.left()), ((1, 0), (1, 0)));
    // but each reservation reads the file fresh under its lock
    assert!(Budget::reserve_at(&p, Caller::Agent, ONE_IMAGE, 0).is_ok());
    assert!(Budget::reserve_at(&p, Caller::Agent, ONE_IMAGE, 0).unwrap_err().contains("0 pictures"));
    assert_eq!(Budget::load(&p).used_images, 1);
    // the person raising the limit elsewhere keeps what was used
    Budget::update(&p, |b| b.images = 3).unwrap();
    assert_eq!((Budget::load(&p).images, Budget::load(&p).used_images), (3, 1));
}

/// Many threads at once (the lock is a file, so threads stand in for processes) get exactly the
/// limit between them.
#[test]
fn concurrent_reservations_get_exactly_the_limit() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("ai-budget.json");
    limits(&p, 5, 0);
    let threads: Vec<_> = (0..12)
        .map(|_| {
            let p = p.clone();
            std::thread::spawn(move || Budget::reserve_at(&p, Caller::Agent, ONE_IMAGE, 0).is_ok())
        })
        .collect();
    let granted = threads.into_iter().map(|t| t.join().unwrap()).filter(|ok| *ok).count();
    assert_eq!(granted, 5);
    assert_eq!(Budget::load(&p).used_images, 5);
    let names: Vec<_> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names.len(), 1, "no lock or temp file is left: {names:?}");
}

/// A lock left by a process that died while holding it is broken after a while.
#[test]
fn a_stale_lock_is_broken() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("ai-budget.json");
    let lock = dir.path().join("ai-budget.json.lock");
    std::fs::write(&lock, b"").unwrap();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(120);
    std::fs::File::options().write(true).open(&lock).unwrap().set_modified(old).unwrap();
    Budget::update(&p, |b| b.images = 2).unwrap();
    assert_eq!(Budget::load(&p).images, 2);
    assert!(!lock.exists());
}
