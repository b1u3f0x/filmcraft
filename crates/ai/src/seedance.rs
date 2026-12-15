//! FilmCraft's Seedance adapter: text- and picture-to-video through BytePlus ModelArk tasks.
//!
//! Derived from the `craft-ai-seedance` adapter in storytold/craft-ai-integrations (MIT OR
//! Apache-2.0; see `NOTICE`). Unlike the upstream copy it also takes a start picture and an
//! optional end picture, an aspect and a length, and it can cancel a task. Result links expire;
//! callers must download what they want to keep.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashMap;
use std::io::Read;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use craft_ai_core::payload::base64_encode;
use craft_ai_core::{
    AiError, Connection, ErrorKind, Event, InputRole, JobId, JobSnapshot, JobState, ModelId, ModelInfo, Output, Payload, Provider, Request, SecretString,
    capability::CapabilityId, endpoint::Endpoint, model::CapabilitySpec, payload::Limits,
};
use serde_json::{Map, Value, json};
use ureq::{Body, http::Response};

/// The adapter name FilmCraft registers this adapter under (the upstream one's, so saved
/// connections keep working).
pub const NAME: &str = "seedance";
/// The model id, the same one the upstream adapter serves.
pub const MODEL: &str = "dreamina-seedance-2-0-260128";
/// The official ModelArk address (a test server on this computer is also allowed).
const OFFICIAL: &str = "https://ark.ap-southeast.bytepluses.com/api/v3";
const TASKS: &str = "/contents/generations/tasks";

// The names of the request fields and values, in one place so a live check can adjust them.
/// Request parameter: the picture shape, one of `ASPECTS`.
pub const PARAM_ASPECT: &str = "aspect";
/// Request parameter: the clip length in whole seconds, `MIN_SECONDS..=MAX_SECONDS`.
pub const PARAM_SECONDS: &str = "seconds";
/// The aspects accepted.
pub const ASPECTS: [&str; 3] = ["16:9", "9:16", "1:1"];
/// Shortest and longest clip, in seconds.
pub const MIN_SECONDS: u64 = 4;
pub const MAX_SECONDS: u64 = 12;
/// Body field for the aspect.
const F_RATIO: &str = "ratio";
/// Body field for the length.
const F_DURATION: &str = "duration";
/// Content item type and field for a picture.
const F_IMAGE: &str = "image_url";
/// Picture roles.
const ROLE_FIRST: &str = "first_frame";
const ROLE_LAST: &str = "last_frame";

/// Where to connect and with which key.
#[derive(Clone, Debug)]
pub struct SeedanceConfig {
    pub base_url: String,
    pub api_key: SecretString,
    pub connect_timeout: Duration,
    pub request_timeout: Duration,
}

impl SeedanceConfig {
    /// A config for `base_url` with `api_key` and the default timeouts. Nothing is checked until
    /// the adapter is built.
    pub fn new(base_url: impl Into<String>, api_key: SecretString) -> Self {
        Self {
            base_url: base_url.into(),
            api_key,
            connect_timeout: Duration::from_secs(10),
            // Pictures travel inside the request body, so allow more than a bare poll needs.
            request_timeout: Duration::from_secs(120),
        }
    }
}

struct Job {
    remote_id: String,
    snapshot: JobSnapshot,
    /// A warning for the first poll after a cancel the provider did not honour.
    notice: Option<String>,
}

/// The FilmCraft Seedance provider.
pub struct FilmcraftSeedance {
    http: Http,
    jobs: Mutex<HashMap<JobId, Job>>,
}

impl std::fmt::Debug for FilmcraftSeedance {
    /// Names the adapter only, so a debug print never shows the key.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FilmcraftSeedance")
    }
}

/// Builds the provider for a saved connection; registered as `"seedance"` in FilmCraft's factory.
pub fn build(conn: &Connection, key: Option<SecretString>) -> Result<Arc<dyn Provider>, AiError> {
    let base = conn.endpoint.as_deref().ok_or_else(|| AiError::invalid("ModelArk address is required"))?;
    let key = key.ok_or_else(|| AiError::new(ErrorKind::Auth, "ModelArk API key is required"))?;
    Ok(Arc::new(FilmcraftSeedance::new(SeedanceConfig::new(base, key))?))
}

impl FilmcraftSeedance {
    /// Whether [`new`](Self::new) accepts `base_url`: the official address or a test server on
    /// this computer, with no query or fragment.
    pub fn address_allowed(base_url: &str) -> bool {
        let base = base_url.trim_end_matches('/');
        !base.contains(['?', '#']) && Endpoint::parse(base).is_ok_and(|e| e.is_loopback() || base == OFFICIAL)
    }

    /// Checks the key is one line and the address is one [`address_allowed`](Self::address_allowed)
    /// accepts, then builds the adapter. It contacts nothing.
    pub fn new(config: SeedanceConfig) -> Result<Self, AiError> {
        if config.api_key.is_empty() || config.api_key.expose().chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err(AiError::invalid("a single-line ModelArk API key is required"));
        }
        let base = config.base_url.trim_end_matches('/');
        Endpoint::parse(base).map_err(|_| AiError::invalid("invalid ModelArk API address"))?;
        if !Self::address_allowed(base) {
            return Err(AiError::invalid("Seedance must use the official BytePlus ModelArk address"));
        }
        Ok(Self { http: Http::new(base.to_owned(), config.api_key, config.connect_timeout, config.request_timeout), jobs: Mutex::new(HashMap::new()) })
    }

    /// The models this adapter serves, and what each can do: a prompt, and up to two pictures
    /// (first frame, then last frame).
    pub fn catalog() -> Vec<ModelInfo> {
        match (ModelId::new(MODEL), CapabilityId::parse("video.generate")) {
            (Ok(id), Ok(cap)) => vec![
                ModelInfo::new(id, "Seedance 2.0")
                    .with(CapabilitySpec::new(cap).accepting(InputRole::Prompt, 1).accepting(InputRole::Source, 2).requiring(InputRole::Prompt)),
            ],
            _ => Vec::new(),
        }
    }

    fn lock(&self) -> Result<MutexGuard<'_, HashMap<JobId, Job>>, AiError> {
        self.jobs.lock().map_err(|_| AiError::new(ErrorKind::Internal, "Seedance job registry unavailable"))
    }
}

/// The `ratio` and `duration` body fields for `params`, refusing anything else.
fn options(params: &Map<String, Value>) -> Result<Vec<(&'static str, Value)>, AiError> {
    let mut out = Vec::new();
    for (key, value) in params {
        match key.as_str() {
            PARAM_ASPECT => match value.as_str() {
                Some(a) if ASPECTS.contains(&a) => out.push((F_RATIO, json!(a))),
                _ => {
                    return Err(AiError::unsupported(format!("aspect must be one of {}", ASPECTS.join(", "))));
                }
            },
            PARAM_SECONDS => match value.as_u64() {
                Some(s) if (MIN_SECONDS..=MAX_SECONDS).contains(&s) => {
                    out.push((F_DURATION, json!(s)));
                }
                _ => {
                    return Err(AiError::unsupported(format!("seconds must be a whole number from {MIN_SECONDS} to {MAX_SECONDS}")));
                }
            },
            other => {
                return Err(AiError::unsupported(format!("Seedance does not take the '{other}' option")));
            }
        }
    }
    Ok(out)
}

/// The body URL for a picture: a data URL for pasted bytes, or a hosted link as is.
fn picture_url(payload: &Payload) -> Result<String, AiError> {
    match payload {
        Payload::Inline { media_type, data } => Ok(format!("data:{};base64,{}", media_type.as_str(), base64_encode(data))),
        Payload::Handle(h) if h.uri.starts_with("https://") => Ok(h.uri.clone()),
        _ => Err(AiError::unsupported("Seedance needs the picture itself or a hosted https link")),
    }
}

impl Provider for FilmcraftSeedance {
    fn models(&self) -> Result<Vec<ModelInfo>, AiError> {
        self.http.get("/contents/generations/tasks?page_num=1&page_size=1")?;
        Ok(Self::catalog())
    }

    fn submit(&self, model: &ModelId, request: &Request) -> Result<JobId, AiError> {
        let info =
            Self::catalog().into_iter().find(|m| &m.id == model).ok_or_else(|| AiError::unsupported(format!("Seedance does not serve model {model}")))?;
        let spec = info.spec_for(&request.capability).ok_or_else(|| AiError::unsupported(format!("{model} cannot do {}", request.capability)))?;
        request.validate(spec, &Limits::default())?;
        let extra = options(&request.params)?;
        let prompt = request
            .inputs
            .iter()
            .find(|i| i.role == InputRole::Prompt)
            .and_then(|i| match &i.payload {
                Payload::Text { text } => Some(text),
                _ => None,
            })
            .filter(|p| !p.is_empty())
            .ok_or_else(|| AiError::invalid("Seedance needs a non-empty text prompt"))?;
        let mut content = vec![json!({"type": "text", "text": prompt})];
        let pictures = request.inputs.iter().filter(|i| i.role == InputRole::Source);
        for (n, input) in pictures.enumerate() {
            let role = if n == 0 { ROLE_FIRST } else { ROLE_LAST };
            content.push(json!({
                "type": F_IMAGE,
                F_IMAGE: {"url": picture_url(&input.payload)?},
                "role": role,
            }));
        }
        let mut body = json!({"model": MODEL, "content": content});
        if let Some(map) = body.as_object_mut() {
            for (k, v) in extra {
                map.insert(k.to_owned(), v);
            }
        }
        if self.lock()?.len() >= 128 {
            return Err(AiError::new(ErrorKind::Quota, "too many tracked Seedance jobs"));
        }
        let reply = self.http.post(TASKS, &body)?;
        let remote = reply
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty() && s.len() <= 96 && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'))
            .ok_or_else(|| AiError::new(ErrorKind::Provider, "ModelArk task ID is invalid"))?;
        let id = JobId::new(format!("ark-{remote}")).map_err(|_| AiError::new(ErrorKind::Provider, "ModelArk task ID cannot be represented"))?;
        self.lock()?.insert(id.clone(), Job { remote_id: remote.to_owned(), snapshot: JobSnapshot::new(JobState::Queued), notice: None });
        Ok(id)
    }

    fn poll(&self, id: &JobId) -> Result<JobSnapshot, AiError> {
        let (remote, prior) = {
            let mut jobs = self.lock()?;
            let job = jobs.get_mut(id).ok_or_else(|| AiError::invalid("unknown Seedance job"))?;
            if job.snapshot.state.is_terminal() {
                let mut stable = job.snapshot.clone();
                stable.events.clear();
                if let Some(message) = job.notice.take() {
                    stable.events.push(Event::Notice { message });
                }
                return Ok(stable);
            }
            (job.remote_id.clone(), job.snapshot.state.clone())
        };
        let reply = self.http.get(&format!("{TASKS}/{remote}"))?;
        if reply.get("id").and_then(Value::as_str) != Some(remote.as_str()) {
            return Err(AiError::new(ErrorKind::Provider, "ModelArk returned a different task ID"));
        }
        let mut snap = match reply.get("status").and_then(Value::as_str).unwrap_or("") {
            "queued" | "pending" => JobSnapshot::new(prior),
            "running" => JobSnapshot::new(JobState::Running { percent: None }),
            "succeeded" => {
                let uri = reply
                    .pointer("/content/video_url")
                    .and_then(Value::as_str)
                    .ok_or_else(|| AiError::new(ErrorKind::Provider, "Seedance result has no video URL"))?;
                let endpoint = Endpoint::parse(uri).map_err(|_| AiError::new(ErrorKind::Provider, "Seedance result URL is invalid"))?;
                if !endpoint.https || endpoint.is_loopback() {
                    return Err(AiError::new(ErrorKind::Provider, "Seedance result URL is unsafe"));
                }
                let mut snap = JobSnapshot::new(JobState::Succeeded);
                snap.events.push(Event::Output(Output { payload: Payload::handle(uri, "video/mp4", None)?, label: None }));
                snap
            }
            "failed" | "expired" => JobSnapshot::new(JobState::Failed { error: AiError::new(ErrorKind::Provider, "Seedance task failed") }),
            "cancelled" => JobSnapshot::new(JobState::Cancelled),
            _ => {
                return Err(AiError::new(ErrorKind::Provider, "ModelArk returned an unknown status"));
            }
        };
        let mut jobs = self.lock()?;
        if let Some(job) = jobs.get_mut(id) {
            if job.snapshot.state.is_terminal() {
                snap = job.snapshot.clone();
                snap.events.clear();
            } else {
                job.snapshot = snap.clone();
            }
        }
        Ok(snap)
    }

    /// Asks ModelArk to delete the task (it only drops a task still waiting), and marks the job
    /// cancelled either way, warning once on the next poll if the delete failed: the job reads as cancelled from now on, so nothing is imported from it.
    fn cancel(&self, id: &JobId) -> Result<(), AiError> {
        let remote = {
            let jobs = self.lock()?;
            let job = jobs.get(id).ok_or_else(|| AiError::invalid("unknown Seedance job"))?;
            if job.snapshot.state.is_terminal() {
                return Ok(());
            }
            job.remote_id.clone()
        };
        // A running task cannot be deleted. The job still reads as cancelled here, but the person
        // is told once that the provider may go on (and charge).
        let stopped = self.http.delete(&format!("{TASKS}/{remote}")).is_ok();
        if let Some(job) = self.lock()?.get_mut(id)
            && !job.snapshot.state.is_terminal()
        {
            job.snapshot = JobSnapshot::new(JobState::Cancelled);
            if !stopped {
                job.notice = Some("ModelArk could not stop the running task; it may still be charged".to_owned());
            }
        }
        Ok(())
    }
}

/// Bounded bearer-auth requests to the configured ModelArk origin. Never follows redirects.
struct Http {
    base: String,
    key: SecretString,
    agent: ureq::Agent,
}

impl Http {
    fn new(base: String, key: SecretString, connect: Duration, request: Duration) -> Self {
        let config = ureq::Agent::config_builder()
            .tls_config(craft_ai_http::tls_config())
            .proxy(craft_ai_http::proxy_for(&base))
            .http_status_as_error(false)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .timeout_connect(Some(connect))
            .timeout_global(Some(request))
            .build();
        Self { base, key, agent: ureq::Agent::new_with_config(config) }
    }

    fn response(&self, response: Result<Response<Body>, ureq::Error>) -> Result<Value, AiError> {
        let response = response.map_err(|_| AiError::new(ErrorKind::Network, "could not reach Ark"))?;
        let status = response.status().as_u16();
        if !response.status().is_success() {
            let kind = match status {
                401 | 403 => ErrorKind::Auth,
                429 => ErrorKind::RateLimited,
                402 => ErrorKind::Quota,
                400 | 404 | 405 | 413 | 422 => ErrorKind::InvalidRequest,
                _ => ErrorKind::Provider,
            };
            return Err(AiError::new(kind, format!("ModelArk answered {status}")));
        }
        let mut bytes = Vec::new();
        response
            .into_body()
            .into_reader()
            .take(1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| AiError::new(ErrorKind::Network, "ModelArk reply ended early"))?;
        if bytes.len() > 1024 * 1024 {
            return Err(AiError::new(ErrorKind::Provider, "ModelArk reply is too large"));
        }
        if bytes.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&bytes).map_err(|_| AiError::new(ErrorKind::Provider, "ModelArk returned invalid JSON"))
    }

    fn get(&self, path: &str) -> Result<Value, AiError> {
        self.response(self.agent.get(format!("{}{path}", self.base)).header("Authorization", format!("Bearer {}", self.key.expose())).call())
    }

    fn delete(&self, path: &str) -> Result<Value, AiError> {
        self.response(self.agent.delete(format!("{}{path}", self.base)).header("Authorization", format!("Bearer {}", self.key.expose())).call())
    }

    fn post(&self, path: &str, value: &Value) -> Result<Value, AiError> {
        let bytes = serde_json::to_vec(value).map_err(|_| AiError::new(ErrorKind::Internal, "could not encode request"))?;
        self.response(
            self.agent
                .post(format!("{}{path}", self.base))
                .header("Authorization", format!("Bearer {}", self.key.expose()))
                .content_type("application/json")
                .send(&bytes),
        )
    }
}
