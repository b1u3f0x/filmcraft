//! FilmCraft's Seedance adapter against a scripted server on this computer. Nothing here reaches
//! the network or the person's AI folder.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use craft_ai_core::conformance::{run_cancel, run_lifecycle, run_rejects, run_unknown_job};
use craft_ai_core::{ErrorKind, Event, InputRole, JobState, ModelId, Payload, Provider, Request, SecretString, capability::CapabilityId};
use filmcraft_ai::seedance::{FilmcraftSeedance, MODEL, SeedanceConfig};
use serde_json::{Value, json};

#[derive(Clone, Debug)]
struct Seen {
    method: String,
    path: String,
    body: Value,
}

/// Answers every request from a fixed script and records what arrived.
struct Server {
    url: String,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Server {
    fn start() -> Self {
        Self::start_with(true, true)
    }

    /// `finishes`: whether a task ever succeeds (else it stays running). `delete_ok`: whether
    /// ModelArk accepts a delete (else it answers 409, as for a running task).
    fn start_with(finishes: bool, delete_ok: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::<Seen>::new()));
        let log = Arc::clone(&seen);
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let log = Arc::clone(&log);
                std::thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 8192];
                    let (head_end, len) = loop {
                        let Ok(n) = stream.read(&mut chunk) else { return };
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            let head = String::from_utf8_lossy(&buf[..i]).to_lowercase();
                            let len = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0);
                            break (i + 4, len);
                        }
                    };
                    while buf.len() < head_end + len {
                        let Ok(n) = stream.read(&mut chunk) else { return };
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                    }
                    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
                    let mut first = head.lines().next().unwrap_or("").split(' ');
                    let method = first.next().unwrap_or("").to_owned();
                    let path = first.next().unwrap_or("").to_owned();
                    let body = serde_json::from_slice(&buf[head_end..]).unwrap_or(Value::Null);
                    let polls = {
                        let mut l = log.lock().unwrap();
                        l.push(Seen { method: method.clone(), path: path.clone(), body });
                        l.iter().filter(|s| s.method == "GET" && s.path.ends_with("/cgt-1")).count()
                    };
                    let reply = match (method.as_str(), path.as_str()) {
                        ("POST", "/v3/contents/generations/tasks") => json!({"id": "cgt-1"}),
                        ("GET", "/v3/contents/generations/tasks/cgt-1") if !finishes || polls < 2 => {
                            json!({"id": "cgt-1", "status": "running"})
                        }
                        ("GET", "/v3/contents/generations/tasks/cgt-1") => json!({
                            "id": "cgt-1", "status": "succeeded",
                            "content": {"video_url": "https://example.com/v.mp4"}
                        }),
                        ("DELETE", _) => json!({}),
                        _ => json!({}),
                    };
                    let status = if method == "DELETE" && !delete_ok {
                        "409 Conflict"
                    } else if path.contains("cgt-1") || method == "POST" || method == "DELETE" {
                        "200 OK"
                    } else {
                        "404 Not Found"
                    };
                    let text = reply.to_string();
                    let _ = write!(
                        stream,
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                        text.len()
                    );
                });
            }
        });
        Self { url: format!("http://127.0.0.1:{port}/v3"), seen }
    }

    fn provider(&self) -> FilmcraftSeedance {
        FilmcraftSeedance::new(SeedanceConfig::new(&self.url, SecretString::new("test-key"))).unwrap()
    }

    fn requests(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    fn posted(&self) -> Value {
        let l = self.requests();
        l.iter().find(|s| s.method == "POST").unwrap().body.clone()
    }
}

fn model() -> ModelId {
    ModelId::new(MODEL).unwrap()
}

fn base() -> Request {
    Request::new(CapabilityId::parse("video.generate").unwrap()).with_input(InputRole::Prompt, Payload::text("a dance"))
}

fn png(b: u8) -> Payload {
    Payload::inline("image/png", vec![b, 1, 2]).unwrap()
}

#[test]
fn text_only_sends_ratio_and_duration() {
    let s = Server::start();
    let p = s.provider();
    let req = base().with_param("aspect", json!("9:16")).with_param("seconds", json!(5));
    p.submit(&model(), &req).unwrap();
    let body = s.posted();
    assert_eq!(body["ratio"], "9:16");
    assert_eq!(body["duration"], 5);
    assert_eq!(body["model"], MODEL);
    assert_eq!(body["content"].as_array().unwrap().len(), 1);
    assert_eq!(body["content"][0], json!({"type": "text", "text": "a dance"}));
}

#[test]
fn no_params_means_no_ratio_or_duration() {
    let s = Server::start();
    s.provider().submit(&model(), &base()).unwrap();
    let body = s.posted();
    assert!(body.get("ratio").is_none() && body.get("duration").is_none(), "{body}");
}

#[test]
fn start_picture_becomes_first_frame() {
    let s = Server::start();
    let req = base().with_input(InputRole::Source, png(9));
    s.provider().submit(&model(), &req).unwrap();
    let content = s.posted()["content"].clone();
    let items = content.as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[1]["type"], "image_url");
    assert_eq!(items[1]["role"], "first_frame");
    let url = items[1]["image_url"]["url"].as_str().unwrap();
    assert!(url.starts_with("data:image/png;base64,"), "{url}");
}

#[test]
fn end_picture_becomes_last_frame() {
    let s = Server::start();
    let req = base().with_input(InputRole::Source, png(1)).with_input(InputRole::Source, png(2));
    s.provider().submit(&model(), &req).unwrap();
    let content = s.posted()["content"].clone();
    let items = content.as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(items[1]["role"], "first_frame");
    assert_eq!(items[2]["role"], "last_frame");
    assert_ne!(items[1]["image_url"]["url"], items[2]["image_url"]["url"]);
}

#[test]
fn unknown_param_is_refused_before_sending() {
    let s = Server::start();
    let p = s.provider();
    let err = p.submit(&model(), &base().with_param("seed", json!(3))).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Unsupported);
    assert!(s.requests().is_empty());
}

#[test]
fn bad_aspect_or_length_is_refused_before_sending() {
    let s = Server::start();
    let p = s.provider();
    for (k, v) in
        [("aspect", json!("4:3")), ("aspect", json!(1)), ("seconds", json!(3)), ("seconds", json!(13)), ("seconds", json!(5.5)), ("seconds", json!("5"))]
    {
        let err = p.submit(&model(), &base().with_param(k, v.clone())).unwrap_err();
        assert!(matches!(err.kind, ErrorKind::Unsupported | ErrorKind::InvalidRequest), "{k}={v}");
    }
    assert!(s.requests().is_empty());
}

#[test]
fn catalog_offers_prompt_and_two_pictures() {
    let m = FilmcraftSeedance::catalog();
    assert_eq!(m.len(), 1);
    let spec = m[0].spec_for(&CapabilityId::parse("video.generate").unwrap()).unwrap();
    assert_eq!(spec.accepts.get(&InputRole::Prompt), Some(&1));
    assert_eq!(spec.accepts.get(&InputRole::Source), Some(&2));
    assert_eq!(spec.requires, vec![InputRole::Prompt]);
}

#[test]
fn lifecycle_cancel_unknown_and_rejects_conform() {
    let s = Server::start();
    let p = s.provider();
    let done = run_lifecycle(&p, &model(), &base()).unwrap();
    assert_eq!(done.state, JobState::Succeeded);
    run_unknown_job(&p).unwrap();
    let mask = base().with_input(InputRole::Mask, png(1));
    run_rejects(&p, &model(), &mask, ErrorKind::Unsupported).unwrap();
}

#[test]
fn a_remote_address_other_than_modelark_is_refused() {
    let key = || SecretString::new("k");
    assert!(FilmcraftSeedance::new(SeedanceConfig::new("https://evil.example/api/v3", key())).is_err());
    assert!(FilmcraftSeedance::new(SeedanceConfig::new("https://ark.ap-southeast.bytepluses.com/api/v3", key())).is_ok());
}

#[test]
fn cancel_conforms_while_the_task_keeps_running() {
    let s = Server::start_with(false, true);
    run_cancel(&s.provider(), &model(), &base()).unwrap();
}

#[test]
fn cancel_deletes_the_task_and_the_next_poll_is_cancelled() {
    let s = Server::start_with(false, true);
    let p = s.provider();
    let job = p.submit(&model(), &base()).unwrap();
    assert!(matches!(p.poll(&job).unwrap().state, JobState::Running { .. }));
    p.cancel(&job).unwrap();
    assert!(s.requests().iter().any(|r| r.method == "DELETE" && r.path == "/v3/contents/generations/tasks/cgt-1"));
    let snap = p.poll(&job).unwrap();
    assert_eq!(snap.state, JobState::Cancelled);
    assert!(snap.events.is_empty(), "no warning when the delete worked");
}

#[test]
fn a_refused_delete_still_cancels_but_warns_once() {
    let s = Server::start_with(false, false);
    let p = s.provider();
    let job = p.submit(&model(), &base()).unwrap();
    p.poll(&job).unwrap();
    p.cancel(&job).unwrap();
    let first = p.poll(&job).unwrap();
    assert_eq!(first.state, JobState::Cancelled);
    assert!(first.events.iter().any(|e| matches!(e, Event::Notice { message } if message.contains("charged"))), "{:?}", first.events);
    assert!(p.poll(&job).unwrap().events.is_empty());
}
