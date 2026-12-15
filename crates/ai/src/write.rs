//! Write jobs: text from a prompt with the `write` tool (`text.complete`). Drama Studio asks for
//! JSON in the prompt and parses the text itself, so models without structured output work.
//!
//! Text is not budgeted (spec: text generation is not capped), but the consent rules are those of
//! Generate: agents need the person's OK already saved, and nothing is sent without it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use craft_ai_client::{AiClient, Plan};
use craft_ai_core::{AppId, ConsentLedger, Disclosure, Event, InputRole, JobState, Locality, Payload};
use filmcraft_engine::Session;
use filmcraft_engine::jobs;

use crate::budget::Caller;
use crate::generate::saved_ledger;
use crate::state::{current_factory, state};
use crate::tools::{APP, WRITE};

/// The longest a write job may take.
const LIMIT: Duration = Duration::from_secs(10 * 60);

/// What a write would send, and where. Nothing is sent to make it.
#[derive(Clone, Debug)]
pub struct WritePlan {
    pub service: String,
    pub model: String,
    pub disclosure: Disclosure,
    /// The person has not agreed yet to sending this to this service.
    pub needs_consent: bool,
}

/// A write job whose text has not been taken.
pub struct PendingWrite {
    pub job: u64,
    out: Arc<Mutex<Option<Result<String, String>>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn plan_inner(s: &mut Session, prompt: &str) -> Result<(Plan, WritePlan), String> {
    if prompt.trim().is_empty() {
        return Err("Write a prompt first.".into());
    }
    let st = state(s);
    let tools = st.tools.as_ref().map_err(|why| format!("AI is not available: {why}"))?;
    let request = tools.request(WRITE).ok_or("The Write tool is not part of the suite yet.")?;
    let plan = tools.plan(WRITE, request.with_input(InputRole::Prompt, Payload::text(prompt)))?;
    let saved = saved_ledger(st);
    let view = WritePlan {
        service: plan.connection_label().to_owned(),
        model: plan.model().as_str().to_owned(),
        disclosure: plan.disclosure().clone(),
        needs_consent: plan.needs_consent(&saved),
    };
    Ok((plan, view))
}

/// Asks the model chosen for Write whether it can take `prompt`. Sends nothing.
///
/// # Errors
/// The sentence to show: no prompt, AI not set up, or no model chosen for Write.
pub fn plan(s: &mut Session, prompt: &str) -> Result<WritePlan, String> {
    plan_inner(s, prompt).map(|(_, v)| v)
}

/// Starts a write job; its text comes from [`take`]. `ledger_for_job` is the person's OK given
/// just now for this job (the window's consent prompt); otherwise the saved OK must cover it.
///
/// # Errors
/// The sentence to show; nothing was sent.
pub fn start(s: &mut Session, prompt: String, caller: Caller, ledger_for_job: Option<ConsentLedger>) -> Result<u64, String> {
    let (plan, view) = plan_inner(s, &prompt)?;
    let ledger = match caller {
        Caller::Agent => {
            let saved = saved_ledger(state(s));
            if plan.needs_consent(&saved) {
                return Err(format!("FilmCraft needs your OK in the window before agents can use {}", view.service));
            }
            saved
        }
        Caller::Person => {
            let ledger = ledger_for_job.unwrap_or_else(|| saved_ledger(state(s)));
            if plan.needs_consent(&ledger) {
                return Err(format!("FilmCraft needs your OK before sending this to {}", view.service));
            }
            ledger
        }
    };
    let app = AppId::new(APP).map_err(|e| e.to_string())?;
    let client = AiClient::standard(app).map_err(|e| e.message)?.with_factory(current_factory());
    let job = jobs::new_job(s, "Writing…".to_owned());
    let (progress, result) = (job.progress.clone(), job.result.clone());
    let out: Arc<Mutex<Option<Result<String, String>>>> = Arc::default();
    let slot = out.clone();
    let run = move || {
        let t0 = Instant::now();
        let r = produce(&client, &plan, &ledger, &progress);
        *lock(&slot) = Some(r.clone());
        jobs::finish(&progress, &result, r.map(|_| "Written".to_owned()), t0);
    };
    let id = jobs::spawn(s, job, false, "ai-write", run).map_err(|e| e.to_string())?;
    state(s).writes.push(PendingWrite { job: id, out });
    Ok(id)
}

/// The text of a finished write job, once; `None` while it runs, after it was taken, or for an
/// unknown job.
pub fn take(s: &mut Session, job: u64) -> Option<Result<String, String>> {
    let ended = s.jobs.iter().find(|j| j.id == job).is_none_or(|j| j.progress.finished.load(Ordering::Acquire));
    let st = s.extensions.get_mut::<crate::AiState>()?;
    let i = st.writes.iter().position(|w| w.job == job)?;
    let got = lock(&st.writes[i].out).take();
    match got {
        Some(r) => {
            st.writes.remove(i);
            Some(r)
        }
        // The thread ended without an answer (it panicked).
        None if ended => {
            st.writes.remove(i);
            Some(Err("The job stopped unexpectedly.".into()))
        }
        None => None,
    }
}

fn produce(client: &AiClient, plan: &Plan, ledger: &ConsentLedger, progress: &Arc<filmcraft_engine::export::Progress>) -> Result<String, String> {
    let cancelled = || progress.cancel.load(Ordering::Relaxed);
    if cancelled() {
        return Err("Cancelled.".into());
    }
    let job = client.start(plan, ledger).map_err(|e| e.message)?;
    let waited = Arc::new(AtomicBool::new(false));
    let watcher = {
        let (job, progress, waited) = (job.clone(), progress.clone(), waited.clone());
        std::thread::Builder::new().name("ai-write-cancel".into()).spawn(move || {
            while !waited.load(Ordering::SeqCst) {
                if progress.cancel.load(Ordering::Relaxed) {
                    if let Err(e) = job.cancel() {
                        log::warn!("AI: the service did not stop the write job: {}", e.message);
                    }
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        })
    };
    let step = match plan.disclosure().locality {
        Locality::Remote => Duration::from_millis(250),
        Locality::Local => Duration::from_millis(50),
    };
    let finished = job.wait(step, LIMIT);
    waited.store(true, Ordering::SeqCst);
    if let Ok(w) = watcher {
        let _ = w.join();
    }
    let finished = finished.map_err(|e| e.message)?;
    match finished.state {
        JobState::Succeeded if cancelled() => return Err("Cancelled.".into()),
        JobState::Succeeded => {}
        JobState::Failed { error } => return Err(error.message),
        JobState::Cancelled => return Err("Cancelled.".into()),
        _ => return Err("The job did not finish.".into()),
    }
    let mut text = String::new();
    for e in finished.events {
        match e {
            Event::TextDelta { text: t } => text.push_str(&t),
            Event::Output(o) => match o.payload {
                Payload::Text { text: t } => text.push_str(&t),
                Payload::Inline { media_type, data } if media_type.as_str().starts_with("application/json") || media_type.as_str().starts_with("text/") => {
                    text.push_str(&String::from_utf8_lossy(&data));
                }
                _ => {}
            },
            _ => {}
        }
    }
    if text.trim().is_empty() {
        return Err("The model sent back no text.".into());
    }
    Ok(text)
}
