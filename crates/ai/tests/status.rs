//! `ai.status` / `ai.tools` and the FilmCraft tools, against a throwaway AI folder.
//!
//! The AI folder comes from `CRAFT_AI_DIR`, which is process-global, and this workspace forbids
//! the `unsafe` that `std::env::set_var` needs. So each test reruns itself in a child process of
//! this test binary with `CRAFT_AI_DIR` set to its own temp dir; the real AI folder is never
//! touched. A shared lock still keeps the children one at a time.

use std::process::Command;
use std::sync::{Mutex, PoisonError};

use filmcraft_ai::TOOLS;
use filmcraft_engine::Session;
use serde_json::{Value, json};

static ENV: Mutex<()> = Mutex::new(());
/// Set in the child, so the test body runs there and not in the parent.
const CHILD: &str = "FILMCRAFT_AI_TEST_CHILD";

/// Runs `body` with `CRAFT_AI_DIR` naming a fresh temp dir: in this process when it is the child,
/// otherwise by starting the child for test `name` and checking that it ran and passed.
fn with_ai_dir(name: &str, body: impl FnOnce()) {
    if std::env::var_os(CHILD).is_some() {
        let dir = std::env::var_os("CRAFT_AI_DIR").filter(|d| !d.is_empty()).expect("CRAFT_AI_DIR must be set in the child");
        filmcraft_ai::set_data_dir_for_tests(std::path::PathBuf::from(dir).join("data"));
        filmcraft_ai::install();
        body();
        return;
    }
    let _guard = ENV.lock().unwrap_or_else(PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(std::env::current_exe().unwrap())
        .args([name, "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD, "1")
        .env("CRAFT_AI_DIR", dir.path())
        .output()
        .unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && text.contains("1 passed"), "child test {name} failed:\n{text}");
}

fn tool_list(v: &Value) -> &Vec<Value> {
    v["tools"].as_array().unwrap()
}

#[test]
fn status_lists_three_tools_unavailable_without_setup() {
    with_ai_dir("status_lists_three_tools_unavailable_without_setup", || {
        let mut s = Session::default();
        let v = s.execute("ai.status", json!({})).unwrap();
        let tools = tool_list(&v);
        let ids: Vec<&str> = tools.iter().map(|t| t["id"].as_str().unwrap()).collect();
        assert_eq!(ids, TOOLS.to_vec());
        for t in tools {
            assert_eq!(t["ready"], json!(false), "{t}");
            assert!(!t["reason"].as_str().unwrap().is_empty(), "{t}");
            assert!(!t["label"].as_str().unwrap().is_empty(), "{t}");
            assert!(t.get("model").is_none(), "{t}");
            assert!(t.get("capability").is_none(), "{t}");
        }
    });
}

#[test]
fn tools_adds_capability() {
    with_ai_dir("tools_adds_capability", || {
        let mut s = Session::default();
        let v = s.execute("ai.tools", json!({})).unwrap();
        let caps: Vec<(&str, &str)> = tool_list(&v).iter().map(|t| (t["id"].as_str().unwrap(), t["capability"].as_str().unwrap())).collect();
        assert_eq!(
            caps,
            vec![("generate-image", "image.generate"), ("generate-video", "video.generate"), ("animate-picture", "video.generate"), ("write", "text.complete")]
        );
    });
}

#[test]
fn animate_picture_role_is_registered_once() {
    with_ai_dir("animate_picture_role_is_registered_once", || {
        let role = filmcraft_ai::animate_role().unwrap();
        assert_eq!(role.id.as_str(), "animate-picture");
        assert_eq!(role.label, "Animate picture");
        assert_eq!(role.capability.as_str(), "video.generate");
        assert_eq!(role.inputs, vec![filmcraft_ai::core::InputRole::Source, filmcraft_ai::core::InputRole::Prompt]);

        let mut s = Session::default();
        filmcraft_ai::state(&mut s);
        filmcraft_ai::state(&mut s);
        // A second session over the same AI folder finds the tool already declared.
        let mut other = Session::default();
        let tools = filmcraft_ai::state(&mut other).tools.as_ref().unwrap();
        let count = tools.report().iter().filter(|t| t.id == "animate-picture").count();
        assert_eq!(count, 1);
        assert!(tools.role("animate-picture").is_some());
        // The declaration went to the temp AI folder, not the real one.
        let dir = std::env::var_os("CRAFT_AI_DIR").unwrap();
        let declared = std::fs::read_dir(dir).unwrap().flatten().any(|e| std::fs::read_to_string(e.path()).is_ok_and(|t| t.contains("animate-picture")));
        assert!(declared);
    });
}

#[test]
fn open_generate_starts_closed() {
    with_ai_dir("open_generate_starts_closed", || {
        let mut s = Session::default();
        assert_eq!(filmcraft_ai::state(&mut s).open_generate, None);
    });
}

#[test]
fn install_twice_is_harmless() {
    with_ai_dir("install_twice_is_harmless", || {
        filmcraft_ai::install();
        let mut s = Session::default();
        assert!(s.execute("ai.status", json!({})).is_ok());
    });
}
