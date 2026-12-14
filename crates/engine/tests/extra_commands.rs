//! Extra commands registered by a downstream crate. Own test binary: the registry is global and
//! built once, so registration must happen before any `command_specs()` call in the process.

use filmcraft_engine::Session;
use filmcraft_engine::commands::{self, CommandSpec};
use serde_json::{Value, json};

fn echo(_: &mut Session, p: &Value) -> filmcraft_engine::Result<Value> {
    Ok(p.clone())
}

fn spec(id: &'static str) -> CommandSpec {
    CommandSpec { id, label: "Echo", menu: &[], shortcut: None, params: "", enabled: |_| Ok(()), run: echo, journal: false, named: Default::default() }
}

#[test]
fn extra_commands_register_run_and_reject_late_or_duplicate() {
    assert_eq!(commands::register_extra(vec![spec("sequence.addEdit")]), Err("duplicate command id"));
    assert!(commands::register_extra(vec![spec("test.ext.echo")]).is_ok());
    let mut s = Session::default();
    assert_eq!(s.execute("test.ext.echo", json!({"a": 1})).unwrap(), json!({"a": 1}));
    assert_eq!(commands::register_extra(vec![spec("test.ext.late")]), Err("command registry already built"));
}
