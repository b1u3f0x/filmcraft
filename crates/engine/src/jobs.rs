//! Background-job helpers shared by the engine's modules and by downstream crates that run their
//! own jobs (they show up in `Session::jobs` like any other).

use std::sync::PoisonError;

use crate::{EngineError, Result, Session};

pub fn new_job(s: &mut Session, label: String) -> crate::Job {
    let id = s.next_job_id();
    crate::Job::new(id, label, crate::JobKind::Other)
}

pub fn spawn(s: &mut Session, job: crate::Job, wait: bool, name: &str, run: impl FnOnce() + Send + 'static) -> Result<u64> {
    let id = job.id;
    let (prog, res) = (job.progress.clone(), job.result.clone());
    let run = crate::export_tools::guard_job(job.progress.clone(), job.result.clone(), run);
    s.jobs.push(job);
    if wait || cfg!(target_arch = "wasm32") {
        run();
    } else if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(run) {
        // the closure was dropped unrun: end the job here, or it would show as running for good
        let msg = format!("could not start the job: {e}");
        finish(&prog, &res, Err(msg.clone()), web_time::Instant::now());
        return Err(EngineError::Other(msg));
    }
    Ok(id)
}

pub type JobResult = std::sync::Mutex<Option<std::result::Result<filmcraft_export::Report, String>>>;

pub fn finish(prog: &filmcraft_export::Progress, res: &JobResult, r: std::result::Result<String, String>, t0: web_time::Instant) {
    use std::sync::atomic::Ordering;
    let secs = t0.elapsed().as_secs_f64();
    let r = match r {
        Ok(status) => {
            *prog.status.lock().unwrap_or_else(PoisonError::into_inner) = status;
            Ok(filmcraft_export::Report { path: String::new(), frames: 0, seconds: secs, bytes: 0, render_fps: 0.0, ..Default::default() })
        }
        Err(e) => {
            *prog.status.lock().unwrap_or_else(PoisonError::into_inner) = e.clone();
            *prog.error.lock().unwrap_or_else(PoisonError::into_inner) = Some(e.clone());
            Err(e)
        }
    };
    // Release: whoever sees `finished` also sees the error written above
    prog.finished.store(true, Ordering::Release);
    *res.lock().unwrap_or_else(PoisonError::into_inner) = Some(r);
}
