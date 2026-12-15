//! The `ai.*` commands.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use craft_ai_client::{AppTools, RoleStatus};
use filmcraft_engine::commands::CommandSpec;
use filmcraft_engine::{EngineError, Result, Session};
use serde_json::{Map, Value, json};

use crate::budget::Caller;
use crate::generate::{self, GenerateRequest, Kind};
use crate::sidecar::request_for_item;
use crate::state::{OpenGenerate, state};
use crate::tools::{TOOLS, fallback};

/// The parameters `ai.generate` and `ai.plan` take.
const GENERATE: &str =
    r#"{"kind":"picture|clip","prompt":str,"start":path?,"end":path?,"aspect":"16:9|9:16|1:1"="9:16","seconds":int?=5,"bin":binId?,"wait":bool=false}"#;

/// The parameters `ai.openGenerate` takes.
const OPEN: &str = r#"{"bin":binId?,"item":id?,"variations":int?=1,"start":path?}"#;

/// The longest `ai.generate` with `wait` blocks.
const WAIT_LIMIT: Duration = Duration::from_secs(16 * 60);

/// Every `ai.*` command, for `register_extra`. They all run as `Caller::Agent`: they spend only
/// the agent budget and never ask for or record consent.
pub fn commands() -> Vec<CommandSpec> {
    vec![
        unjournaled("ai.status", "AI Status", "{}", status),
        unjournaled("ai.tools", "AI Tools", "{}", tools),
        unjournaled("ai.generate", "AI Generate", GENERATE, generate_cmd),
        unjournaled("ai.plan", "AI Plan", GENERATE, plan_cmd),
        unjournaled("ai.jobs", "AI Jobs", "{}", jobs_cmd),
        unjournaled("ai.cancel", "AI Cancel", r#"{"job":id}"#, cancel_cmd),
        unjournaled("ai.regenerate", "AI Regenerate", r#"{"item":id,"variations":int?=1}"#, regenerate_cmd),
        unjournaled("ai.openGenerate", "Generate…", OPEN, open_generate_cmd),
    ]
}

/// A command kept out of the journal: replaying a macro must never spend money again.
fn unjournaled(id: &'static str, label: &'static str, params: &'static str, run: fn(&mut Session, &Value) -> Result<Value>) -> CommandSpec {
    CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: |_| Ok(()), run, journal: false, named: Default::default() }
}

fn fail(e: impl Into<String>) -> EngineError {
    EngineError::Other(e.into())
}

fn bad(cmd: &str, msg: &str) -> EngineError {
    EngineError::BadParams { cmd: cmd.to_owned(), msg: msg.to_owned() }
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

/// The request in `ai.generate` / `ai.plan` parameters.
fn request(cmd: &str, p: &Value) -> Result<GenerateRequest> {
    let kind = match p["kind"].as_str() {
        Some("picture") => Kind::Picture,
        Some("clip") => Kind::Clip,
        _ => return Err(bad(cmd, "`kind` must be \"picture\" or \"clip\"")),
    };
    let prompt = p["prompt"].as_str().ok_or_else(|| bad(cmd, "need `prompt`"))?.to_owned();
    let path = |k: &str| p[k].as_str().filter(|s| !s.is_empty()).map(PathBuf::from);
    let seconds = match &p["seconds"] {
        Value::Null => None,
        v => Some(v.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| bad(cmd, "`seconds` must be a whole number"))?),
    };
    let aspect = p["aspect"].as_str().unwrap_or(generate::DEFAULT_ASPECT).to_owned();
    let req = GenerateRequest { kind, prompt, start: path("start"), end: path("end"), aspect, seconds, bin: p["bin"].as_u64(), regenerate_of: None, dir: None };
    Ok(req.with_absolute_paths())
}

/// `ai.generate` → `{"job"}`; with `wait`, `{"job","items"}` once imported (an error when the
/// job failed or was cancelled).
fn generate_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let req = request("ai.generate", p)?;
    let job = generate::start(s, req, Caller::Agent, None).map_err(fail)?;
    if !p["wait"].as_bool().unwrap_or(false) {
        return Ok(json!({ "job": job }));
    }
    let t0 = Instant::now();
    loop {
        generate::poll(s);
        if let Some(r) = state(s).records.iter().find(|r| r.job == job) {
            return if r.state == "done" { Ok(json!({ "job": job, "items": r.items })) } else { Err(fail(r.message.clone())) };
        }
        if t0.elapsed() > WAIT_LIMIT {
            return Err(fail(format!("job {job} is still running; see ai.jobs")));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `ai.plan` → `{"tool","service","model","disclosure","estimate","needsConsent","work","shapeAndLength"}`.
/// Sends nothing. `needsConsent` reads the person's OK on file now; `shapeAndLength` is false when
/// the service picks the shape and length itself (they are then not sent).
fn plan_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let req = request("ai.plan", p)?;
    let v = generate::plan(s, &req).map_err(fail)?;
    Ok(json!({
        "tool": v.tool,
        "service": v.service,
        "model": v.model,
        "disclosure": v.disclosure,
        "estimate": v.estimate,
        "needsConsent": v.needs_consent,
        "work": { "images": v.work.images, "videoSeconds": v.work.video_seconds },
        "shapeAndLength": v.shape_and_length,
    }))
}

/// `ai.jobs {}` → `{"jobs":[{"job","state":"running|done|failed|cancelled","items","message"?}]}`.
fn jobs_cmd(s: &mut Session, _: &Value) -> Result<Value> {
    let st = state(s);
    let running = st.pending.iter().map(|p| json!({ "job": p.job, "state": "running", "tool": p.tool, "prompt": p.request.prompt, "items": [] }));
    let ended = st.records.iter().map(|r| json!({ "job": r.job, "state": r.state, "items": r.items, "message": r.message }));
    Ok(json!({ "jobs": running.chain(ended).collect::<Vec<_>>() }))
}

/// `ai.cancel {"job":id}` → `{"job","cancelling":true}`: asks a running generate job to stop.
fn cancel_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let job = p["job"].as_u64().ok_or_else(|| bad("ai.cancel", "need `job`"))?;
    if !state(s).pending.iter().any(|j| j.job == job) {
        return Err(fail(format!("no running AI job {job}")));
    }
    if let Some(j) = s.jobs.iter().find(|j| j.id == job) {
        j.progress.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    Ok(json!({ "job": job, "cancelling": true }))
}

/// `ai.regenerate {"item":id,"variations":1..4}` → `{"jobs":[id],"error"?}`: new takes from the
/// item's sidecar, into the item's bin.
fn regenerate_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let id = p["item"].as_u64().ok_or_else(|| bad("ai.regenerate", "need `item`"))?;
    let n = p["variations"].as_u64().unwrap_or(1);
    if !(1..=4).contains(&n) {
        return Err(bad("ai.regenerate", "`variations` must be 1 to 4"));
    }
    let req = request_for_item(s, id).map_err(fail)?;
    let mut jobs = Vec::new();
    for _ in 0..n {
        match generate::start(s, req.clone(), Caller::Agent, None) {
            Ok(job) => jobs.push(job),
            Err(e) if jobs.is_empty() => return Err(fail(e)),
            Err(e) => return Ok(json!({ "jobs": jobs, "error": e })),
        }
    }
    Ok(json!({ "jobs": jobs }))
}

/// `ai.openGenerate {"bin"?,"item"?,"variations"?,"start"?}` → `{"open":true}`: asks the window to
/// open Generate…, filled in from `item`'s sidecar (Regenerate, Make Variations: `variations`
/// takes) or on a clip from the picture `start` (Animate…). Sends nothing: the person presses Make.
fn open_generate_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "ai.openGenerate";
    let variations = match &p["variations"] {
        Value::Null => 1,
        v => v.as_u64().filter(|n| (1..=4).contains(n)).and_then(|n| u32::try_from(n).ok()).ok_or_else(|| bad(CMD, "`variations` must be 1 to 4"))?,
    };
    let item = p["item"].as_u64();
    if let Some(id) = item {
        // refused now, so a caller hears why rather than a dialog opening empty
        request_for_item(s, id).map_err(fail)?;
    }
    let start = p["start"].as_str().filter(|s| !s.is_empty()).map(PathBuf::from);
    if item.is_some() && start.is_some() {
        return Err(bad(CMD, "give `item` or `start`, not both"));
    }
    state(s).open_generate = Some(OpenGenerate { bin: p["bin"].as_u64(), item, variations, start });
    Ok(json!({ "open": true }))
}
