//! The `ai.*` commands.

use craft_ai_client::{AppTools, RoleStatus};
use filmcraft_engine::commands::CommandSpec;
use filmcraft_engine::{Result, Session};
use serde_json::{Map, Value, json};

use crate::state::state;
use crate::tools::{TOOLS, fallback};

/// Every `ai.*` command, for `register_extra`.
pub fn commands() -> Vec<CommandSpec> {
    vec![query("ai.status", "AI Status", status), query("ai.tools", "AI Tools", tools)]
}

fn query(id: &'static str, label: &'static str, run: fn(&mut Session, &Value) -> Result<Value>) -> CommandSpec {
    CommandSpec { id, label, menu: &[], shortcut: None, params: "{}", enabled: |_| Ok(()), run, journal: false, named: Default::default() }
}

/// `ai.status {}` → `{"tools":[{"id","label","ready","reason"?,"model"?}]}`.
fn status(s: &mut Session, _: &Value) -> Result<Value> {
    Ok(json!({ "tools": list(&state(s).tools, false) }))
}

/// `ai.tools {}` → as `ai.status`, each tool with its `capability`.
fn tools(s: &mut Session, _: &Value) -> Result<Value> {
    Ok(json!({ "tools": list(&state(s).tools, true) }))
}

/// FilmCraft's tools in [`TOOLS`] order with their status now.
fn list(tools: &std::result::Result<AppTools, String>, capability: bool) -> Vec<Value> {
    TOOLS
        .iter()
        .map(|&id| {
            let (fallback_label, fallback_cap) = fallback(id);
            let role = tools.as_ref().ok().and_then(|t| t.role(id));
            let mut o = Map::new();
            o.insert("id".into(), json!(id));
            o.insert("label".into(), json!(role.as_ref().map_or(fallback_label, |r| r.label.as_str())));
            let st = match tools {
                Ok(t) => t.status(id),
                Err(why) => RoleStatus::Unavailable { reason: format!("AI is not available: {why}") },
            };
            match st {
                RoleStatus::Ready(ready) => {
                    o.insert("ready".into(), json!(true));
                    o.insert("model".into(), json!(ready.model_label));
                }
                RoleStatus::Unavailable { reason } => {
                    o.insert("ready".into(), json!(false));
                    o.insert("reason".into(), json!(reason));
                }
            }
            if capability {
                o.insert("capability".into(), json!(role.as_ref().map_or(fallback_cap, |r| r.capability.as_str())));
            }
            Value::Object(o)
        })
        .collect()
}
