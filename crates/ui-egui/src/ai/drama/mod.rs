//! Drama Studio: a series kept beside the saved project, built stage by stage (Story, Episodes,
//! Cast, References, Shot list, Voices, Animatic). The left column lists the stages with their
//! status marks; the right side shows the chosen stage.
//!
//! The panel is the person's alone: in a pass of control input it is drawn disabled, edits made
//! in such a pass are dropped, and a field of the panel that holds the keyboard gives it up
//! ([`super::release_focus`]). Agents use the `drama.*` commands instead, which never approve and
//! spend only within the agent budget. A run that sends to a service asks for the person's OK
//! first when the OK on file does not cover it, with craft-ai's consent prompt; a run that makes
//! pictures shows how many it makes and how many the series' cap has left before it runs.
//!
//! Automation keys: `drama` (the heading), `drama.saveFirst`, `drama.newTitle`, `drama.new`,
//! `drama.stage.<stage>`, `drama.run`, `drama.approve`, `drama.message`, `drama.consent`,
//! `drama.episode`, and those of each stage's view ([`cast`], [`shots`], [`stages`]).

mod cast;
mod shots;
mod stages;

use craft::ui::buttons::Button;
use craft::ui::contract::Entry;
use craft::ui::contract::{Bind, Props as _, Show as _};
use craft::ui::display::{Shade, Text};
use craft::ui::pickers::Select;
use craft::ui::runtime::env::Label as UiLabel;
use craft::ui::style::TypeRole;
use craft::ui::text::TextField;
use craft_ai_core::{ConsentLedger, Disclosure};
use craft_ai_egui::{ConsentPromptState, TimedConsentChoice, consent_prompt_with_terms};
use egui::Ui;
use filmcraft_ai::generate::{self, GenerateRequest};
use filmcraft_ai::{Caller, Kind};
use filmcraft_drama::model::{Series, Stage, Status};
use filmcraft_drama::stages::Runner;
use filmcraft_drama::stages::references::What;
use filmcraft_engine::Session;
use serde_json::json;

use crate::FilmcraftApp;

/// Candidates a References run makes per outfit and plate.
pub(crate) const CANDIDATES: u32 = 2;

/// What the panel keeps between frames, on the session.
#[derive(Default)]
pub(crate) struct DramaUi {
    stage: Option<Stage>,
    episode: u32,
    new_title: String,
    download_voices: bool,
    message: String,
    consent: Option<Consent>,
    /// `(id, name)` of the narration voices, read once.
    voices: Vec<(String, String)>,
    /// `(id, name)` of the library's entries, read again after a library action.
    library: Option<Vec<(String, String)>>,
    last_rect: Option<egui::Rect>,
}

/// A run waiting for the person's OK.
struct Consent {
    run: Run,
    disclosure: Disclosure,
    prompt: ConsentPromptState,
}

/// A stage run the person asked for.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Run {
    Story,
    Episodes,
    Cast,
    References(What),
    ShotList(u32),
    Voices(u32, bool),
    Animatic(u32),
}

/// What the person did in this pass, applied after drawing.
pub(crate) enum Action {
    New,
    Run(Run),
    Approve(Stage),
    Consent(TimedConsentChoice),
    Pick(filmcraft_drama::RefTarget, Option<usize>),
    UndoPick(filmcraft_drama::RefTarget),
    Library(&'static str, String),
    PreviewVoice(String),
    PlayLine(String, String),
    OpenSequence(u64),
}

/// The mark before a stage's name in the list.
pub(crate) fn mark(status: Status) -> &'static str {
    match status {
        Status::Approved => "✓",
        Status::Ready => "●",
        Status::Stale | Status::Failed => "!",
        Status::Running => "…",
        Status::NotStarted => "○",
    }
}

pub(crate) fn show(app: &mut FilmcraftApp, ui: &mut Ui) {
    let person = !app.synthetic_pass;
    let mut d = std::mem::take(app.session.extensions.get_or_insert_with(DramaUi::default));
    if !person {
        super::release_focus(ui, d.last_rect);
    }
    let rect = ui.max_rect();
    let ui = &mut crate::panels::padded_body(ui, rect);
    let action = egui::ScrollArea::vertical()
        .id_salt("drama.scroll")
        .show(ui, |ui| ui.add_enabled_ui(person, |ui| body(&mut app.session, ui, &mut d, person)).inner)
        .inner;
    d.last_rect = Some(rect);
    if let Some(action) = action.filter(|_| person) {
        act(app, &mut d, action);
    }
    *app.session.extensions.get_or_insert_with(DramaUi::default) = d;
}

/// Opens the series beside the saved project when there is one and none is open.
fn open_beside(s: &mut Session) {
    if filmcraft_drama::open_series(s).is_ok() {
        return;
    }
    let Some(project) = s.path.clone() else { return };
    if filmcraft_drama::store::folder_for(std::path::Path::new(&project)).join("series.json").exists()
        && let Err(e) = s.execute("drama.open", json!({}))
    {
        log::warn!("Drama: the series beside the project could not be opened: {e}");
    }
}

fn body(s: &mut Session, ui: &mut Ui, d: &mut DramaUi, person: bool) -> Option<Action> {
    Text::new(tl!("Drama Studio")).role(TypeRole::Title).automation_key("drama").show(ui);
    if s.path.is_none() {
        Text::new(tl!("Save the project first: a drama series is kept in a folder beside the project file."))
            .shade(Shade::Muted)
            .automation_key("drama.saveFirst")
            .show(ui);
        return None;
    }
    open_beside(s);
    let Ok((_, series)) = filmcraft_drama::open_series(s) else {
        let mut action = None;
        ui.horizontal(|ui| {
            TextField::new(tl!("Series title"), Bind::bound(&mut d.new_title)).width_chars(28).automation_key("drama.newTitle").show(ui);
            if Button::new(tl!("New Series")).enabled(!d.new_title.trim().is_empty()).automation_key("drama.new").show(ui).clicked() {
                action = Some(Action::New);
            }
        });
        message(ui, d);
        return action;
    };
    let before = series.clone();
    if d.voices.is_empty() {
        d.voices = voice_list(s);
    }
    if d.library.is_none() {
        d.library = Some(
            filmcraft_drama::library::load(&filmcraft_drama::library::folder())
                .map(|l| l.entries.into_iter().map(|e| (e.id, e.name)).collect())
                .unwrap_or_default(),
        );
    }
    let Ok((_, series)) = filmcraft_drama::open_series(s) else { return None };
    if d.episode == 0 || !series.episodes.iter().any(|e| e.number == d.episode) {
        d.episode = series.episodes.first().map_or(1, |e| e.number);
    }
    let mut action = None;
    ui.horizontal(|ui| {
        Text::new(UiLabel::from(series.title.clone())).role(TypeRole::Heading).show(ui);
        if !series.episodes.is_empty() {
            let entries: Vec<_> = series
                .episodes
                .iter()
                .map(|e| Entry::new(e.number, format!("{} {}: {}", tl!("Episode"), e.number, e.title)).key(e.number.to_string()))
                .collect();
            if let Some(n) = Select::new(tl!("Episode"), Bind::given(d.episode), &entries).automation_key("drama.episode").show(ui).value().copied() {
                d.episode = n;
            }
        }
    });
    ui.separator();
    let stage = *d.stage.get_or_insert(Stage::Story);
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(140.0);
            for st in Stage::ALL {
                let label = format!("{} {}", mark(series.stage(st)), crate::i18n::I18N.t(crate::i18n::lang(), st.label()));
                if Button::new(UiLabel::from(label)).automation_key(format!("drama.stage.{}", st.name())).show(ui).clicked() {
                    d.stage = Some(st);
                }
            }
        });
        ui.separator();
        ui.vertical(|ui| {
            action = stage_view(ui, series, stage, d);
        });
    });
    let series = filmcraft_drama::open_series(s).map(|(_, x)| x).ok();
    if let Some(series) = series
        && *series != before
    {
        if person {
            // the stage whose result was edited keeps its state; later ones go stale (the cap is
            // not a result)
            let mut only_cap = before.clone();
            only_cap.cap = series.cap.clone();
            if only_cap != *series {
                filmcraft_drama::mark_changed(series, stage);
            }
            if let Err(e) = filmcraft_drama::save_open(s) {
                d.message = e;
            }
        } else {
            *series = before;
        }
    }
    action
}

/// The chosen stage: its state, its view, Run and Approve.
fn stage_view(ui: &mut Ui, series: &mut Series, stage: Stage, d: &mut DramaUi) -> Option<Action> {
    let state = series.stages.iter().find(|x| x.stage == stage).cloned();
    let (status, msg) = state.map_or((Status::NotStarted, String::new()), |x| (x.status, x.message));
    let gate = filmcraft_drama::can_run(series, stage);
    Text::new(UiLabel::from(crate::i18n::I18N.t(crate::i18n::lang(), stage.label()).to_owned())).role(TypeRole::Heading).show(ui);
    Text::new(UiLabel::from(format!("{} {}", mark(status), status_text(status)))).automation_key("drama.status").show(ui);
    if !msg.is_empty() {
        Text::new(UiLabel::from(msg)).shade(Shade::Muted).automation_key("drama.stageMessage").show(ui);
    }
    if let Err(why) = &gate {
        Text::new(UiLabel::from(why.clone())).shade(Shade::Muted).show(ui);
    }
    let mut action = None;
    ui.horizontal(|ui| {
        let run = match stage {
            Stage::Story => Run::Story,
            Stage::Episodes => Run::Episodes,
            Stage::Cast => Run::Cast,
            Stage::References => Run::References(What::All),
            Stage::ShotList => Run::ShotList(d.episode),
            Stage::Voices => Run::Voices(d.episode, d.download_voices),
            Stage::Animatic => Run::Animatic(d.episode),
        };
        let label = match stage {
            Stage::Animatic => tlf!("Build v{n}", n = series.episodes.iter().find(|e| e.number == d.episode).map_or(1, |e| e.sequences.len() + 1)),
            _ if matches!(status, Status::NotStarted) => tl!("Run").to_owned(),
            _ => tl!("Run Again").to_owned(),
        };
        let running = status == Status::Running;
        if Button::new(UiLabel::from(label)).enabled(gate.is_ok() && !running && d.consent.is_none()).automation_key("drama.run").show(ui).clicked() {
            action = Some(Action::Run(run));
        }
        if Button::new(tl!("Approve"))
            .enabled(matches!(status, Status::Ready | Status::Stale) && gate.is_ok())
            .automation_key("drama.approve")
            .show(ui)
            .clicked()
        {
            action = Some(Action::Approve(stage));
        }
    });
    message(ui, d);
    if let Some(c) = d.consent.as_mut() {
        ui.add_space(8.0);
        Text::new(tl!("Your OK is needed")).role(TypeRole::Title).automation_key("drama.consent").show(ui);
        if let Some(choice) = ui.group(|ui| consent_prompt_with_terms(ui, &c.disclosure, "FilmCraft", &mut c.prompt)).inner {
            action = Some(Action::Consent(choice));
        }
    }
    ui.add_space(6.0);
    let view = match stage {
        Stage::Story | Stage::Episodes => stages::show(ui, series, stage),
        Stage::Cast | Stage::References => cast::show(ui, series, stage, &d.voices, d.library.as_deref()),
        Stage::ShotList | Stage::Voices | Stage::Animatic => shots::show(ui, series, stage, d.episode, &mut d.download_voices),
    };
    action = action.or(view);
    action
}

fn status_text(status: Status) -> &'static str {
    match status {
        Status::NotStarted => tl!("Not started"),
        Status::Running => tl!("Running…"),
        Status::Ready => tl!("Ready to approve"),
        Status::Approved => tl!("Approved"),
        Status::Stale => tl!("Out of date: an earlier stage changed"),
        Status::Failed => tl!("Failed"),
    }
}

fn message(ui: &mut Ui, d: &DramaUi) {
    if !d.message.is_empty() {
        Text::new(UiLabel::from(d.message.clone())).shade(Shade::Muted).automation_key("drama.message").show(ui);
    }
}

/// What a run sends, when it sends anything: the plan's disclosure and whether the OK on file
/// covers it.
fn plan_of(s: &mut Session, run: &Run) -> Result<Option<(Disclosure, bool)>, String> {
    match run {
        Run::Story | Run::Episodes | Run::Cast | Run::ShotList(_) => {
            if matches!(run, Run::Story) && filmcraft_drama::open_series(s).is_ok_and(|(_, x)| !x.source.script.trim().is_empty()) {
                return Ok(None);
            }
            let plan = filmcraft_ai::write::plan(s, "drama")?;
            Ok(Some((plan.disclosure, plan.needs_consent)))
        }
        Run::References(_) => {
            let req = GenerateRequest {
                kind: Kind::Picture,
                prompt: "drama".into(),
                start: None,
                end: None,
                aspect: "9:16".into(),
                seconds: None,
                bin: None,
                regenerate_of: None,
                dir: None,
            };
            let view = generate::plan(s, &req)?;
            Ok(Some((view.disclosure, view.needs_consent)))
        }
        Run::Voices(..) | Run::Animatic(_) => Ok(None),
    }
}

/// Runs `run` as the person, with the OK `ledger` gave for it (`None`: the OK on file).
fn start(s: &mut Session, run: &Run, ledger: Option<ConsentLedger>) -> Result<String, String> {
    let runner = Runner::person(ledger);
    match run {
        Run::Story => filmcraft_drama::stages::story::run(s, None, None, None, &runner).map(|_| tl!("Writing the story…").to_owned()),
        Run::Episodes => filmcraft_drama::stages::episodes::run(s, &runner).map(|_| tl!("Splitting the episodes…").to_owned()),
        Run::Cast => filmcraft_drama::stages::cast::run(s, &runner).map(|_| tl!("Finding the cast…").to_owned()),
        Run::References(what) => {
            filmcraft_drama::stages::references::run(s, what, CANDIDATES, &runner).map(|jobs| tlf!("Making {n} pictures…", n = jobs.len()))
        }
        Run::ShotList(ep) => filmcraft_drama::stages::shots::run(s, *ep, &runner).map(|_| tl!("Planning the shots…").to_owned()),
        Run::Voices(ep, download) => {
            if voices_step(!filmcraft_drama::stages::voices::missing_for(s, *ep).is_empty(), *download) == VoicesStep::Download {
                return s
                    .execute("tts.downloadVoices", json!({}))
                    .map(|_| tl!("Downloading the natural voices (see Jobs): run Voices again when it has finished.").to_owned())
                    .map_err(|e| e.to_string());
            }
            filmcraft_drama::stages::voices::run(s, *ep, false).map(|_| tl!("Speaking the lines…").to_owned())
        }
        Run::Animatic(ep) => filmcraft_drama::stages::animatic::build(s, *ep).map(|(_, name)| tlf!("Built {name}", name = name)),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum VoicesStep {
    /// Speak the lines (or say which voices are missing).
    Speak,
    /// Start the voice download as a job; the person runs Voices again when it has finished.
    Download,
}

/// What Run does in Voices: a download the person asked for runs as a job, never on the window.
fn voices_step(missing: bool, download: bool) -> VoicesStep {
    if missing && download { VoicesStep::Download } else { VoicesStep::Speak }
}

/// `(id, name)` of every narration voice `tts.voices` lists.
fn voice_list(s: &mut Session) -> Vec<(String, String)> {
    let Ok(v) = s.execute("tts.voices", json!({})) else { return Vec::new() };
    v["voices"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| Some((x["id"].as_str()?.to_owned(), x["name"].as_str().unwrap_or_default().to_owned())))
        .collect()
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn act(app: &mut FilmcraftApp, d: &mut DramaUi, action: Action) {
    let s = &mut app.session;
    d.message.clear();
    let result: Result<String, String> = match action {
        Action::New => s.execute("drama.new", json!({"title": d.new_title.trim()})).map(|_| String::new()).map_err(|e| e.to_string()),
        Action::Approve(stage) => filmcraft_drama::approve(s, stage, Caller::Person).map(|()| String::new()),
        Action::Run(run) => match plan_of(s, &run) {
            Err(why) => Err(why),
            Ok(Some((disclosure, true))) => {
                d.consent = Some(Consent { run, disclosure, prompt: ConsentPromptState::default() });
                Ok(String::new())
            }
            Ok(_) => start(s, &run, None),
        },
        Action::Consent(choice) => match (d.consent.take(), choice) {
            (Some(c), TimedConsentChoice::Allow(term)) => {
                let ai = filmcraft_ai::state(s);
                ai.ledger = generate::saved_ledger(ai);
                let for_job = ai.ledger.agree(&c.disclosure, term, now_secs());
                let mut note = String::new();
                if term.remembers() {
                    let saved = match ai.tools.as_ref().ok().and_then(|t| t.client().consent_file()) {
                        Some(file) => file.save(&ai.ledger).map_err(|e| e.message),
                        None => Err(tl!("there is no AI folder").to_owned()),
                    };
                    if let Err(why) = saved {
                        note = tlf!("Your OK could not be saved, so FilmCraft will ask again next time: {why}", why = why);
                    }
                }
                start(s, &c.run, Some(for_job)).map(|m| if note.is_empty() { m } else { format!("{m} {note}") })
            }
            _ => Ok(tl!("Nothing was sent.").to_owned()),
        },
        Action::Pick(target, i) => filmcraft_drama::stages::references::pick(s, &target, i).map(|()| String::new()),
        Action::UndoPick(target) => filmcraft_drama::stages::references::undo_pick(s, &target).map(|()| String::new()),
        Action::Library(what, id) => {
            d.library = None;
            let dir = filmcraft_drama::library::folder();
            let r = match what {
                "saveCharacter" => filmcraft_drama::library::save_character(s, &dir, &id),
                "saveLocation" => filmcraft_drama::library::save_location(s, &dir, &id),
                _ => filmcraft_drama::library::use_entry(s, &dir, &id),
            };
            r.map(|_| tl!("Done.").to_owned())
        }
        Action::PreviewVoice(id) => {
            let voice =
                filmcraft_drama::open_series(s).ok().and_then(|(_, x)| x.characters.iter().find(|c| c.id == id).map(|c| c.voice.clone())).unwrap_or_default();
            s.execute("tts.preview", json!({"sample": true, "voice": voice.voice, "pitch": voice.pitch, "pace": voice.pace}))
                .map_err(|e| e.to_string())
                .and_then(|_| app.play_tts_preview().map(|_| String::new()))
        }
        Action::PlayLine(speaker, text) => {
            let voice = filmcraft_drama::open_series(s)
                .ok()
                .and_then(|(_, x)| x.characters.iter().find(|c| c.id == speaker).map(|c| c.voice.clone()))
                .unwrap_or_default();
            s.execute("tts.preview", json!({"text": text, "voice": voice.voice, "pitch": voice.pitch, "pace": voice.pace}))
                .map_err(|e| e.to_string())
                .and_then(|_| app.play_tts_preview().map(|_| String::new()))
        }
        Action::OpenSequence(id) => s.execute("sequence.open", json!({"item": id})).map(|_| String::new()).map_err(|e| e.to_string()),
    };
    match result {
        Ok(m) => d.message = m,
        Err(why) => d.message = why,
    }
}

#[cfg(test)]
mod tests {
    use super::{VoicesStep, voices_step};

    #[test]
    fn a_missing_voice_download_starts_as_a_job() {
        assert_eq!(voices_step(true, true), VoicesStep::Download);
        assert_eq!(voices_step(true, false), VoicesStep::Speak, "Voices then says what is missing");
        assert_eq!(voices_step(false, true), VoicesStep::Speak);
    }
}
