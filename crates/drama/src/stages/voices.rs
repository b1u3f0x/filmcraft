//! Stage 6, Voices: every line of an episode spoken with its speaker's local voice
//! (`tts.preview`), saved as `voices/e<ep>-s<scene>-sh<shot>-l<n>.wav`. Lines are made one per
//! poll as one engine job (progress per line; a cancel keeps the lines already made). Then each
//! shot is made long enough for its lines. Emotion is kept on the line but not spoken.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use filmcraft_engine::Session;
use filmcraft_engine::commands::CommandSpec;
use filmcraft_engine::jobs;
use filmcraft_engine::{Result, narration};
use serde_json::{Value, json};

use super::{answer, with_series};
use crate::commands::{bad, fail, unjournaled};
use crate::model::{Series, Stage, Status};
use crate::state::{can_run, mark_changed, open_series, save_open, state};

/// Silence counted per line, and once per shot, when fitting a shot to its lines.
pub const GAP_PER_LINE: f32 = 0.3;
pub const SHOT_PADDING: f32 = 0.5;

/// A Voices run in progress.
pub struct VoiceRun {
    pub job: u64,
    pub progress: Arc<filmcraft_export::Progress>,
    pub result: Arc<jobs::JobResult>,
    pub folder: PathBuf,
    pub episode: u32,
    /// Lines still to speak: (scene index, shot index, line index).
    pub queue: Vec<(usize, usize, usize)>,
    pub started: std::time::Instant,
}

pub fn commands() -> Vec<CommandSpec> {
    vec![unjournaled("drama.voices", "Make Drama Voices", r#"{"episode":int,"download":bool=false,"wait":bool=false}"#, voices_cmd)]
}

fn voices_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let episode = p["episode"].as_u64().ok_or_else(|| bad("drama.voices", "need `episode`"))? as u32;
    let job = run(s, episode, p["download"].as_bool().unwrap_or(false)).map_err(fail)?;
    Ok(answer(s, Stage::Voices, Some(job), p["wait"].as_bool().unwrap_or(false)))
}

/// The voice ids `tts.voices` lists as not installed.
fn missing_voices(s: &mut Session) -> Vec<String> {
    let Ok(v) = s.execute("tts.voices", json!({})) else { return Vec::new() };
    v["voices"].as_array().into_iter().flatten().filter(|x| x["installed"] == json!(false)).filter_map(|x| x["id"].as_str().map(str::to_owned)).collect()
}

/// The voices `episode`'s speakers use that are not installed yet (none when no series is open).
pub fn missing_for(s: &mut Session, episode: u32) -> Vec<String> {
    let Ok((_, series)) = open_series(s) else { return Vec::new() };
    let used = voices_used(series, episode);
    missing_voices(s).into_iter().filter(|v| used.contains(v)).collect()
}

/// The voices the episode's speakers use.
fn voices_used(series: &Series, episode: u32) -> Vec<String> {
    let mut out: Vec<String> = series
        .episodes
        .iter()
        .filter(|e| e.number == episode)
        .flat_map(|e| &e.scenes)
        .flat_map(|sc| &sc.shots)
        .flat_map(|sh| &sh.lines)
        .filter(|l| !l.text.trim().is_empty())
        .filter_map(|l| series.characters.iter().find(|c| c.id == l.speaker))
        .map(|c| c.voice.voice.clone())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Starts Voices for `episode`; the engine job's id.
///
/// # Errors
/// No series open, Shot List not approved, no such episode, natural voices needed but missing
/// (and not asked to download), or the download failed.
pub fn run(s: &mut Session, episode: u32, download: bool) -> std::result::Result<u64, String> {
    let (folder, series) = open_series(s)?;
    can_run(series, Stage::Voices)?;
    let ep = series.episodes.iter().find(|e| e.number == episode).ok_or_else(|| format!("There is no episode {episode}"))?;
    if ep.scenes.is_empty() {
        return Err(format!("Episode {episode} has no shots yet: make its shot list first"));
    }
    let used = voices_used(series, episode);
    if state(s).voices.iter().any(|r| r.folder == folder && r.episode == episode) {
        return Err(format!("Voices for episode {episode} are already being made"));
    }
    let missing: Vec<String> = missing_voices(s).into_iter().filter(|v| used.contains(v)).collect();
    if !missing.is_empty() {
        if !narration::natural_voices_available() {
            return Err(format!("This build of FilmCraft cannot use natural voices ({}): pick built-in voices for those characters", missing.join(", ")));
        }
        if !download {
            return Err(format!(
                "The natural voices ({}) are not downloaded yet: run again with download: true to download them (336 MB), or pick built-in voices",
                missing.join(", ")
            ));
        }
        s.execute("tts.downloadVoices", json!({"wait": true})).map_err(|e| format!("The natural voices could not be downloaded: {e}"))?;
        let still: Vec<String> = missing_voices(s).into_iter().filter(|v| used.contains(v)).collect();
        if !still.is_empty() {
            return Err(format!("The natural voices could not be downloaded ({} still missing)", still.join(", ")));
        }
    }
    let (_, series) = open_series(s)?;
    let ep = series.episodes.iter_mut().find(|e| e.number == episode).ok_or("the episode was removed")?;
    let mut queue = Vec::new();
    for (a, sc) in ep.scenes.iter_mut().enumerate() {
        for (b, sh) in sc.shots.iter_mut().enumerate() {
            for (c, l) in sh.lines.iter_mut().enumerate() {
                l.voice_file = None;
                l.voice_seconds = None;
                if !l.text.trim().is_empty() {
                    queue.push((a, b, c));
                }
            }
        }
    }
    queue.reverse(); // popped from the end, so lines are spoken in order
    series.set_stage(Stage::Voices, Status::Running, "Speaking the lines…");
    save_open(s)?;
    std::fs::create_dir_all(folder.join("voices")).map_err(|e| format!("Could not make {}: {e}", folder.join("voices").display()))?;
    let job = jobs::new_job(s, format!("Voices for episode {episode}"));
    job.progress.total.store(queue.len() as u64, Ordering::Relaxed);
    let run = VoiceRun { job: job.id, progress: job.progress.clone(), result: job.result.clone(), folder, episode, queue, started: std::time::Instant::now() };
    s.jobs.push(job);
    let id = run.job;
    state(s).voices.push(run);
    Ok(id)
}

/// `voices/e1-s2-sh3-l1.wav`: numbers only, so any line text makes a safe name.
pub fn voice_file(episode: u32, scene: u32, shot: u32, line: usize) -> PathBuf {
    Path::new("voices").join(format!("e{episode}-s{scene}-sh{shot}-l{}.wav", line + 1))
}

/// Speaks the next line of `r`; `Err` ends the run.
fn speak_next(s: &mut Session, r: &mut VoiceRun) -> std::result::Result<(), String> {
    let Some((a, b, c)) = r.queue.pop() else { return Ok(()) };
    let episode = r.episode;
    let (rel, params) = with_series(s, &r.folder, |series| {
        let ep = series.episodes.iter().find(|e| e.number == episode).ok_or("the episode was removed")?;
        let sc = ep.scenes.get(a).ok_or("the shot list changed while voices were made")?;
        let sh = sc.shots.get(b).ok_or("the shot list changed while voices were made")?;
        let l = sh.lines.get(c).ok_or("the shot list changed while voices were made")?;
        let voice = series.characters.iter().find(|x| x.id == l.speaker).map(|x| x.voice.clone()).unwrap_or_default();
        let rel = voice_file(episode, sc.number, sh.number, c);
        let mut p = json!({ "text": l.text, "pitch": voice.pitch, "pace": voice.pace });
        if !voice.voice.is_empty() {
            p["voice"] = json!(voice.voice);
        }
        Ok((rel, p))
    })?;
    let mut params = params;
    params["path"] = json!(r.folder.join(&rel).to_string_lossy());
    let out = s.execute("tts.preview", params).map_err(|e| format!("A line could not be spoken: {e}"))?;
    let seconds = out["seconds"].as_f64().unwrap_or(0.0) as f32;
    with_series(s, &r.folder, |series| {
        let l = series
            .episodes
            .iter_mut()
            .find(|e| e.number == episode)
            .and_then(|e| e.scenes.get_mut(a))
            .and_then(|sc| sc.shots.get_mut(b))
            .and_then(|sh| sh.lines.get_mut(c))
            .ok_or("the shot list changed while voices were made")?;
        l.voice_file = Some(rel);
        l.voice_seconds = Some(seconds);
        Ok(())
    })?;
    r.progress.done.fetch_add(1, Ordering::Relaxed);
    Ok(())
}

/// Each shot of `episode` at least as long as its spoken lines with their gaps.
fn fit_shots(series: &mut Series, episode: u32) {
    for sh in series.episodes.iter_mut().filter(|e| e.number == episode).flat_map(|e| &mut e.scenes).flat_map(|sc| &mut sc.shots) {
        let voiced: Vec<f32> = sh.lines.iter().filter_map(|l| l.voice_seconds).collect();
        if voiced.is_empty() {
            continue;
        }
        let need = voiced.iter().sum::<f32>() + GAP_PER_LINE * voiced.len() as f32 + SHOT_PADDING;
        sh.seconds = sh.seconds.max(need);
    }
}

/// Runs each frame: speaks one line of each run, and ends runs that are done, cancelled or failed.
pub fn poll(s: &mut Session) {
    if state(s).voices.is_empty() {
        return;
    }
    for mut r in std::mem::take(&mut state(s).voices) {
        let cancelled = r.progress.cancel.load(Ordering::Relaxed);
        let step = if cancelled { Err("Cancelled; the lines already spoken are kept".to_owned()) } else { speak_next(s, &mut r) };
        let ending = match step {
            Err(why) => Some(Err(why)),
            Ok(()) if r.queue.is_empty() => Some(Ok(())),
            Ok(()) => None,
        };
        let Some(end) = ending else {
            state(s).voices.push(r);
            continue;
        };
        let episode = r.episode;
        let saved = with_series(s, &r.folder, |series| {
            fit_shots(series, episode);
            match &end {
                Ok(()) => series.set_stage(Stage::Voices, Status::Ready, ""),
                Err(why) => series.set_stage(Stage::Voices, Status::Failed, why.clone()),
            }
            mark_changed(series, Stage::Voices);
            Ok(())
        });
        let result = match (end, saved) {
            (Ok(()), Ok(())) => Ok(format!("Voices for episode {episode} made")),
            (Err(why), _) | (_, Err(why)) => Err(why),
        };
        jobs::finish(&r.progress, &r.result, result, r.started);
    }
}
