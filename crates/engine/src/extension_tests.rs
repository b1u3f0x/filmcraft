//! Session extensions and pollers. The extra-command hook lives in `tests/extra_commands.rs`
//! because the command registry is process-global and built once.

use crate::Session;

struct Counter(u32);

#[test]
fn extensions_store_typed_state() {
    let mut s = Session::default();
    assert_eq!(s.extensions.get::<u32>(), None);
    assert_eq!(*s.extensions.get_or_insert_with(|| 5u32), 5);
    assert_eq!(s.extensions.get::<u32>(), Some(&5));
    *s.extensions.get_mut::<u32>().unwrap() += 1;
    assert_eq!(s.extensions.get::<u32>(), Some(&6));
    // an existing value is kept
    assert_eq!(*s.extensions.get_or_insert_with(|| 99u32), 6);
}

fn bump(s: &mut Session) {
    if let Some(c) = s.extensions.get_mut::<Counter>() {
        c.0 += 1;
    }
}

#[test]
fn poller_runs_on_poll_persistence() {
    crate::register_poller(bump);
    let mut s = Session::default();
    s.extensions.get_or_insert_with(|| Counter(0));
    s.poll_persistence();
    assert_eq!(s.extensions.get::<Counter>().map(|c| c.0), Some(1));
}
