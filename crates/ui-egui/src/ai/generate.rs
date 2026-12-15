//! Generate…: the person's dialog for a picture or a clip (Project panel ▸ New Item ▸ Generate…,
//! an item's Regenerate / Make Variations / Animate…), the consent prompt and the progress card.
//!
//! The engine's `ai.openGenerate` only asks for the dialog ([`AiState::open_generate`]); nothing is
//! sent until the person presses **Make**. Make plans the request; when the person's OK on record
//! does not cover it, craft-ai's consent prompt asks with its four durations, and only a duration
//! that remembers is saved to the consent file ("this time only" covers the jobs being started and
//! nothing else). The jobs run as `Caller::Person`, outside the agent budget, so the dialog is the
//! person's alone: in a pass of control input it is drawn disabled and its fields give up the
//! keyboard ([`super::release_focus`]). An agent may propose a request (`ai.openGenerate` opens the
//! dialog filled in); only the person can approve it and pay: control input can neither press Make,
//! change a field, nor agree in the prompt.
//!
//! What the person approves is what was drawn: a request to open never replaces a dialog that is
//! already open (it is dropped), Make and Allow are refused in the pass a dialog first appears,
//! the fields are locked while the consent prompt is open, and the full path of the start picture
//! and of any end picture is shown, since those files are uploaded (an end picture is dropped
//! when the start picture changes, so none the person can't see is sent).
//!
//! Shape and length are clip settings, and are offered only while the chosen service takes them
//! (FilmCraft's Seedance); otherwise the dialog says the service sets them and they are not sent.
//!
//! Automation keys: `ai.generate` (the dialog), `ai.generate.kind`, `.prompt`, `.start`, `.shape`,
//! `.length`, `.byService` (shape and length set by the service), `.startPath`, `.endPath`,
//! `.model`, `.setup` (Set up AI…, when the tool can't run), `.takes`, `.estimate`, `.cancel`,
//! `.make`, `.message`, `.consent` (the prompt's heading); `ai.jobs` (the progress card) and
//! `ai.jobs.<job>`.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use craft::host::{PickRequest, Picked};
use craft::ui::buttons::Button;
use craft::ui::choice::Segmented;
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _};
use craft::ui::dialog::Dialog;
use craft::ui::display::{Shade, Text};
use craft::ui::pickers::Select;
use craft::ui::runtime::env::Label as UiLabel;
use craft::ui::style::TypeRole;
use craft::ui::text::TextField;
use craft_ai_client::RoleStatus;
use craft_ai_core::{CostEstimate, JobState};
use craft_ai_egui::{ConsentPromptState, ProgressAction, TimedConsentChoice, consent_prompt_with_terms, job_progress};
use egui::Ui;
use filmcraft_ai::generate::{self, DEFAULT_SECONDS};
use filmcraft_ai::{AiState, Caller, GenerateRequest, Kind, OpenGenerate, PlanView};
use filmcraft_engine::Session;
use filmcraft_engine::project::{ItemId, MediaRef};
use serde_json::{Value, json};

use crate::FilmcraftApp;

/// The shapes a request may have, as the dialog lists them.
const SHAPES: [&str; 3] = ["16:9", "9:16", "1:1"];
/// The shape a new dialog starts on.
const DEFAULT_SHAPE: &str = "9:16";
/// Clip lengths, in seconds.
const LENGTHS: std::ops::RangeInclusive<u32> = 4..=12;
/// Pictures a clip may start from (what the services take inline).
const START_PICTURES: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

/// The Generate dialog and the progress card, kept on the session next to the AI state.
#[derive(Default)]
struct GenerateUi {
    /// The open dialog.
    form: Option<Form>,
    /// Jobs started from the window, newest last, for the progress card; closing the card forgets
    /// them (the Progress panel still lists running ones).
    jobs: Vec<Started>,
    /// Where the dialog was last drawn, to tell its fields' keyboard focus.
    last_rect: Option<egui::Rect>,
}

/// A job Make started.
struct Started {
    job: u64,
    estimate: Option<CostEstimate>,
}

/// What the dialog holds between frames.
struct Form {
    kind: Kind,
    prompt: String,
    start: Option<PathBuf>,
    end: Option<PathBuf>,
    aspect: String,
    seconds: u32,
    bin: Option<u64>,
    regenerate_of: Option<u64>,
    /// Takes Make starts.
    variations: u32,
    /// The request the lines below were read for; read again when it changes (a status may ask
    /// the key store, and a plan reads the start picture).
    read_for: Option<GenerateRequest>,
    /// The model the tool uses, or why it can't run.
    status: Result<String, String>,
    /// The plan of the request (`None` while there is no description).
    plan: Option<Result<PlanView, String>>,
    /// The consent prompt Make opened, with what it is for.
    consent: Option<Consent>,
    /// The result of the last action.
    message: String,
    /// The dialog has been drawn in an earlier pass: until then Make and Allow act on nothing, so
    /// the person never approves what they have not seen.
    drawn: bool,
}

struct Consent {
    request: GenerateRequest,
    view: PlanView,
    prompt: ConsentPromptState,
}

impl Form {
    /// A dialog as `ai.openGenerate` asked for it: filled in from an item's sidecar, or on a clip
    /// from a start picture.
    fn open(s: &Session, open: OpenGenerate) -> Self {
        let mut form = Form {
            kind: Kind::Clip,
            prompt: String::new(),
            start: None,
            end: None,
            aspect: DEFAULT_SHAPE.to_owned(),
            seconds: DEFAULT_SECONDS,
            bin: open.bin,
            regenerate_of: None,
            variations: open.variations.clamp(1, 4),
            read_for: None,
            status: Err(String::new()),
            plan: None,
            consent: None,
            message: String::new(),
            drawn: false,
        };
        if let Some(item) = open.item {
            match filmcraft_ai::request_for_item(s, item) {
                Ok(req) => {
                    form.kind = req.kind;
                    form.prompt = req.prompt;
                    form.start = req.start;
                    form.end = req.end;
                    form.aspect = req.aspect;
                    form.seconds = req.seconds.unwrap_or(DEFAULT_SECONDS);
                    form.bin = req.bin;
                    form.regenerate_of = req.regenerate_of;
                }
                Err(why) => form.message = why,
            }
        }
        if let Some(start) = open.start {
            form.kind = Kind::Clip;
            form.start = Some(start);
        }
        form
    }

    /// The request the dialog describes now.
    fn request(&self) -> GenerateRequest {
        let clip = self.kind == Kind::Clip;
        GenerateRequest {
            kind: self.kind,
            prompt: self.prompt.clone(),
            start: self.start.clone().filter(|_| clip),
            end: self.end.clone().filter(|_| clip && self.start.is_some()),
            aspect: self.aspect.clone(),
            seconds: clip.then_some(self.seconds),
            bin: self.bin,
            regenerate_of: self.regenerate_of,
            dir: None,
        }
    }

    /// Reads the tool's status and the plan again when the request changed.
    fn refresh(&mut self, s: &mut Session) {
        let req = self.request();
        if self.read_for.as_ref() == Some(&req) {
            return;
        }
        self.status = status_of(filmcraft_ai::state(s), generate::tool_for(&req));
        self.plan = (!req.prompt.trim().is_empty() && self.status.is_ok()).then(|| generate::plan(s, &req));
        self.read_for = Some(req);
    }

    fn can_make(&self) -> bool {
        self.consent.is_none() && matches!(self.plan, Some(Ok(_)))
    }
}

/// The model a tool uses (with its service), or why it can't run.
fn status_of(ai: &AiState, tool: &str) -> Result<String, String> {
    match &ai.tools {
        Ok(tools) => match tools.status(tool) {
            RoleStatus::Ready(ready) => Ok(tlf!("{model} ({service})", model = ready.model_label, service = ready.connection_label)),
            RoleStatus::Unavailable { reason } => Err(reason),
        },
        Err(why) => Err(tlf!("AI is not available: {why}", why = why)),
    }
}

/// What the person did in the dialog this pass.
enum Action {
    Make,
    Close,
    SetUp,
    PickFile,
    Consent(TimedConsentChoice),
}

/// Once per frame: opens the dialog when `ai.openGenerate` asked, draws it, the consent prompt and
/// the progress card. Builds no AI state unless something asked for the dialog.
pub(crate) fn frame(app: &mut FilmcraftApp, ui: &mut Ui) {
    let asked = app.session.extensions.get_mut::<AiState>().and_then(|ai| ai.open_generate.take());
    if asked.is_none() && app.session.extensions.get::<GenerateUi>().is_none() {
        return;
    }
    let mut g = std::mem::take(app.session.extensions.get_or_insert_with(GenerateUi::default));
    match (asked, g.form.is_some()) {
        (Some(open), false) => g.form = Some(Form::open(&app.session, open)),
        // the person's dialog stays as they see it: a request to open another is dropped
        (Some(_), true) => log::info!("AI: Generate… is already open; the request to open it again was dropped"),
        (None, _) => {}
    }
    let person = !app.synthetic_pass;
    if !person {
        super::release_focus(ui, g.last_rect);
    }
    if g.form.is_some() {
        dialog(app, ui, &mut g, person);
    } else {
        g.last_rect = None;
    }
    progress(app, ui, &mut g);
    *app.session.extensions.get_or_insert_with(GenerateUi::default) = g;
}

/// The Generate dialog.
fn dialog(app: &mut FilmcraftApp, ui: &mut Ui, g: &mut GenerateUi, person: bool) {
    let Some(form) = g.form.as_mut() else { return };
    form.refresh(&mut app.session);
    let seen = form.drawn;
    let selected = selected_picture(&app.session);
    let mut open = true;
    let shown = Dialog::new(tl!("Generate"))
        .id_salt("ai.generate")
        .automation_key("ai.generate")
        .opened(Bind::bound(&mut open))
        .initial_focus(craft::ui::runtime::focus::Initial::Keep)
        .show(ui, |ui, _| {
            // A measuring run of the body gets its own ids (the consent prompt's widgets are plain
            // egui ones) and acts on nothing.
            let live = !ui.is_sizing_pass();
            let salt = if live { "ai.generate.body" } else { "ai.generate.sizing" };
            // One rule for control input: the whole dialog is disabled in its passes.
            let action = ui.push_id(salt, |ui| ui.add_enabled_ui(person, |ui| ui.vertical(|ui| body(ui, form, selected.as_deref(), person)).inner).inner).inner;
            action.filter(|_| live)
        });
    g.last_rect = Some(shown.output.response.rect);
    if let Some(form) = g.form.as_mut() {
        form.drawn = true;
    }
    if !open {
        g.form = None;
        return;
    }
    // Belt and braces: a control-input pass acts on nothing here, whatever was reported.
    let Some(action) = shown.inner.flatten().filter(|_| person) else { return };
    // Make and Allow only act on a dialog the person has seen as it is
    if !seen && matches!(action, Action::Make | Action::Consent(_)) {
        return;
    }
    match action {
        Action::Close => g.form = None,
        Action::SetUp => {
            g.form = None;
            if let Err(why) = crate::panels::settings::open(app, "integrations") {
                app.ui.status = why;
            }
        }
        Action::PickFile => pick_start(app),
        Action::Make => make(app, g),
        Action::Consent(choice) => consent(app, g, choice),
    }
}

/// The dialog's rows, laid out as the spec's sketch; the action the person took.
fn body(ui: &mut Ui, f: &mut Form, selected: Option<&Path>, person: bool) -> Option<Action> {
    // Locked while the consent prompt is open: the prompt is for the request as it stands.
    let editable = f.consent.is_none();
    let mut action = ui.add_enabled_ui(editable, |ui| fields(ui, f, selected, person && editable)).inner;
    ui.horizontal(|ui| {
        Text::new(tl!("Model")).show(ui);
        match &f.status {
            Ok(model) => {
                Text::new(UiLabel::from(model.clone())).automation_key("ai.generate.model").show(ui);
            }
            Err(reason) => {
                Text::new(UiLabel::from(reason.clone())).shade(Shade::Muted).automation_key("ai.generate.model").show(ui);
                if Button::new(tl!("Set up AI…")).automation_key("ai.generate.setup").show(ui).clicked() {
                    action = Some(Action::SetUp);
                }
            }
        }
    });
    if f.variations > 1 {
        let takes = tlf!("Make starts {n} takes.", n = f.variations);
        Text::new(UiLabel::from(takes)).shade(Shade::Muted).automation_key("ai.generate.takes").show(ui);
    }
    ui.horizontal(|ui| {
        Text::new(tl!("Estimated")).show(ui);
        let estimate = match &f.plan {
            Some(Ok(view)) => view.estimate.as_ref().map(craft_ai_egui::text::cost_text).unwrap_or_default(),
            _ => String::new(),
        };
        // the estimate is for one take; Make starts them all
        let estimate = if f.variations > 1 && !estimate.is_empty() { tlf!("{cost} per take × {n}", cost = estimate, n = f.variations) } else { estimate };
        Text::new(UiLabel::from(estimate)).automation_key("ai.generate.estimate").show(ui);
        if Button::new(tl!("Cancel")).automation_key("ai.generate.cancel").show(ui).clicked() {
            action = Some(Action::Close);
        }
        if Button::new(tl!("Make")).enabled(f.can_make()).automation_key("ai.generate.make").show(ui).clicked() {
            action = Some(Action::Make);
        }
    });
    if let Some(Err(why)) = &f.plan {
        Text::new(UiLabel::from(why.clone())).shade(Shade::Muted).show(ui);
    }
    if !f.message.is_empty() {
        Text::new(UiLabel::from(f.message.clone())).shade(Shade::Muted).automation_key("ai.generate.message").show(ui);
    }
    if let Some(c) = f.consent.as_mut() {
        ui.add_space(8.0);
        Text::new(tl!("Your OK is needed")).role(TypeRole::Title).automation_key("ai.generate.consent").show(ui);
        if let Some(choice) = ui.group(|ui| consent_prompt_with_terms(ui, &c.view.disclosure, "FilmCraft", &mut c.prompt)).inner {
            action = Some(Action::Consent(choice));
        }
    }
    action
}

/// The request's fields; changes count only in the person's passes. Start from ▸ File… is the
/// action it returns.
fn fields(ui: &mut Ui, f: &mut Form, selected: Option<&Path>, person: bool) -> Option<Action> {
    let mut action = None;
    let kinds = [Entry::new(0u8, tl!("Picture")).key("picture"), Entry::new(1u8, tl!("Clip")).key("clip")];
    let kind = u8::from(f.kind == Kind::Clip);
    if let Some(k) =
        Segmented::new(tl!("Picture or clip"), Bind::given(kind), &kinds).automation_key("ai.generate.kind").show(ui).value().copied().filter(|_| person)
    {
        f.kind = if k == 1 { Kind::Clip } else { Kind::Picture };
    }
    ui.horizontal(|ui| {
        Text::new(tl!("Description")).show(ui);
        TextField::new(tl!("Description"), Bind::bound(&mut f.prompt))
            .wraps()
            .lines(2)
            .max_lines(6)
            .width_chars(40)
            .automation_key("ai.generate.prompt")
            .show(ui);
    });
    if f.kind == Kind::Clip {
        ui.horizontal(|ui| {
            Text::new(tl!("Start from")).show(ui);
            if let Some(picked) = start_select(ui, f, selected, person) {
                action = Some(picked);
            }
        });
    }
    // A picture's shape is never sent, so it is not offered; a clip's only to a service that
    // takes it.
    let by_service = matches!(&f.plan, Some(Ok(view)) if !view.shape_and_length);
    if f.kind == Kind::Clip && by_service {
        Text::new(tl!("Shape and length: set by the service")).shade(Shade::Muted).automation_key("ai.generate.byService").show(ui);
    } else if f.kind == Kind::Clip {
        ui.horizontal(|ui| {
            Text::new(tl!("Shape")).show(ui);
            let shapes: Vec<_> = SHAPES.iter().map(|s| Entry::new((*s).to_owned(), (*s).to_owned()).key(s.replace(':', "x"))).collect();
            if let Some(shape) = Select::new(tl!("Shape"), Bind::given(f.aspect.clone()), &shapes)
                .automation_key("ai.generate.shape")
                .show(ui)
                .value()
                .cloned()
                .filter(|_| person)
            {
                f.aspect = shape;
            }
            Text::new(tl!("Length")).show(ui);
            let lengths: Vec<_> = LENGTHS.map(|n| Entry::new(n, tlf!("{n} s", n = n)).key(n.to_string())).collect();
            if let Some(n) =
                Select::new(tl!("Length"), Bind::given(f.seconds), &lengths).automation_key("ai.generate.length").show(ui).value().copied().filter(|_| person)
            {
                f.seconds = n;
            }
        });
    }
    // the whole paths: these files are uploaded
    let req = f.request();
    if let Some(start) = &req.start {
        let sends = tlf!("Sends {path}", path = start.display());
        Text::new(UiLabel::from(sends)).shade(Shade::Muted).automation_key("ai.generate.startPath").show(ui);
    }
    if let Some(end) = &req.end {
        let sends = tlf!("Sends {path} as the last frame", path = end.display());
        Text::new(UiLabel::from(sends)).shade(Shade::Muted).automation_key("ai.generate.endPath").show(ui);
    }
    action
}

/// The Start from row: none, the start picture in use, the picture selected in the project, or a
/// file to pick.
fn start_select(ui: &mut Ui, f: &mut Form, selected: Option<&Path>, person: bool) -> Option<Action> {
    const NONE: u8 = 0;
    const CURRENT: u8 = 1;
    const SELECTED: u8 = 2;
    const FILE: u8 = 3;
    let name = |p: &Path| p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned());
    let mut entries = vec![Entry::new(NONE, tl!("None").to_owned()).key("none")];
    if let Some(start) = &f.start {
        entries.push(Entry::new(CURRENT, name(start)).key("current"));
    }
    let other = selected.filter(|p| f.start.as_deref() != Some(*p));
    entries.push(Entry::new(SELECTED, tl!("Selected project picture").to_owned()).key("selected").enabled(other.is_some()));
    entries.push(Entry::new(FILE, tl!("File…").to_owned()).key("file"));
    let current = if f.start.is_some() { CURRENT } else { NONE };
    match Select::new(tl!("Start from"), Bind::given(current), &entries).automation_key("ai.generate.start").show(ui).value().copied().filter(|_| person) {
        Some(NONE) => {
            f.start = None;
            f.end = None;
        }
        Some(SELECTED) => {
            // an end picture went with the old start: it is not sent with another
            f.start = other.map(Path::to_path_buf);
            f.end = None;
        }
        Some(FILE) => return Some(Action::PickFile),
        _ => {}
    }
    None
}

/// The first selected project item that is a picture a clip can start from.
fn selected_picture(s: &Session) -> Option<PathBuf> {
    s.state.project_selection.iter().find_map(|id| picture_of(s, *id))
}

/// The file of `item` when it is a picture of a kind a clip can start from.
fn picture_of(s: &Session, item: ItemId) -> Option<PathBuf> {
    let path = file_of(s, item)?;
    let ext = path.extension()?.to_string_lossy().to_ascii_lowercase();
    START_PICTURES.contains(&ext.as_str()).then_some(path)
}

/// The media file of `item`, when it is a file item.
fn file_of(s: &Session, item: ItemId) -> Option<PathBuf> {
    match &s.project.item(item)?.as_media()?.media {
        MediaRef::File { path } => Some(PathBuf::from(path)),
        _ => None,
    }
}

/// Start from ▸ File…: the picked picture becomes the start (the dialog may have closed meanwhile).
fn pick_start(app: &mut FilmcraftApp) {
    let request = PickRequest::open("aiStart").filter(tl!("Pictures"), &START_PICTURES);
    app.pick_ui(request, |app, picked| {
        let Picked::Paths(paths) = picked else { return };
        let Some(path) = paths.into_iter().next() else { return };
        if let Some(form) = app.session.extensions.get_mut::<GenerateUi>().and_then(|g| g.form.as_mut()) {
            // an end picture went with the old start: it is not sent with another
            form.start = Some(path);
            form.end = None;
        }
    });
}

/// Make: plans the request, then starts it or asks for the person's OK first.
fn make(app: &mut FilmcraftApp, g: &mut GenerateUi) {
    let Some(form) = g.form.as_mut() else { return };
    form.message.clear();
    let req = form.request();
    match generate::plan(&mut app.session, &req) {
        Err(why) => form.message = why,
        Ok(view) if view.needs_consent => form.consent = Some(Consent { request: req, view, prompt: ConsentPromptState::default() }),
        // the plan read the OK on file; each take checks it again as it starts
        Ok(view) => start_takes(app, g, req, view.estimate, None, None),
    }
}

/// The person's answer in the consent prompt: a remembered OK is saved to the consent file; one
/// for this time only covers the takes being started and is not kept.
fn consent(app: &mut FilmcraftApp, g: &mut GenerateUi, choice: TimedConsentChoice) {
    let Some(form) = g.form.as_mut() else { return };
    let Some(c) = form.consent.take() else { return };
    form.message.clear();
    if form.request() != c.request {
        // the fields are locked while the prompt is open; should they differ anyway, ask again
        form.message = tl!("The request changed: press Make again.").to_owned();
        return;
    }
    let TimedConsentChoice::Allow(term) = choice else {
        form.message = tl!("Nothing was sent.").to_owned();
        return;
    };
    let ai = filmcraft_ai::state(&mut app.session);
    // Agreed on the OK on file now, so saving it never brings back one withdrawn elsewhere.
    ai.ledger = generate::saved_ledger(ai);
    let for_job = ai.ledger.agree(&c.view.disclosure, term, now_secs());
    let mut note = None;
    if term.remembers() {
        let saved = match ai.tools.as_ref().ok().and_then(|t| t.client().consent_file()) {
            Some(file) => file.save(&ai.ledger).map_err(|e| e.message),
            None => Err(tl!("there is no AI folder").to_owned()),
        };
        if let Err(why) = saved {
            note = Some(tlf!("Your OK could not be saved, so FilmCraft will ask again next time: {why}", why = why));
        }
    }
    start_takes(app, g, c.request, c.view.estimate, Some(for_job), note);
}

/// Starts the dialog's takes as the person's jobs, with the OK the prompt just gave (`None`: the
/// OK on file). Once one runs the dialog closes (a second Make would pay again); `note` and any
/// take that could not start go to the status line. When none starts, the dialog stays open with
/// the reason.
fn start_takes(
    app: &mut FilmcraftApp,
    g: &mut GenerateUi,
    req: GenerateRequest,
    estimate: Option<CostEstimate>,
    ledger: Option<craft_ai_core::ConsentLedger>,
    note: Option<String>,
) {
    let Some(form) = g.form.as_mut() else { return };
    let mut started = 0;
    let mut failed = None;
    for _ in 0..form.variations {
        match generate::start(&mut app.session, req.clone(), Caller::Person, ledger.clone()) {
            Ok(job) => {
                g.jobs.push(Started { job, estimate: estimate.clone() });
                started += 1;
            }
            Err(why) => {
                failed = Some(why);
                break;
            }
        }
    }
    if started == 0 {
        form.message = [note, failed].into_iter().flatten().collect::<Vec<_>>().join(" ");
        return;
    }
    g.form = None;
    let status: Vec<String> = [note, failed].into_iter().flatten().collect();
    if !status.is_empty() {
        app.ui.status = status.join(" ");
    }
}

/// Unix seconds now (0 before 1970, which reads timed agreements as still valid).
fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The progress card of the jobs started from the window: a bar per running job with Cancel, and
/// how each finished one ended, until the person closes it.
fn progress(app: &mut FilmcraftApp, ui: &mut Ui, g: &mut GenerateUi) {
    if g.jobs.is_empty() {
        return;
    }
    let ai = filmcraft_ai::state(&mut app.session);
    let rows: Vec<(u64, Option<CostEstimate>, Result<(), String>)> = g
        .jobs
        .iter()
        .map(|s| {
            let ended = ai.records.iter().find(|r| r.job == s.job);
            let state = match ended {
                None if ai.pending.iter().any(|p| p.job == s.job) => Ok(()),
                None => Err(String::new()),
                Some(r) if r.state == "done" => Err(tlf!("Done: {n} item(s) in the bin.", n = r.items.len())),
                Some(r) => Err(r.message.clone()),
            };
            (s.job, s.estimate.clone(), state)
        })
        .collect();
    let mut open = true;
    let shown = Dialog::new(tl!("Generating"))
        .id_salt("ai.jobs")
        .automation_key("ai.jobs")
        .modeless()
        .initial_focus(craft::ui::runtime::focus::Initial::Keep)
        .opened(Bind::bound(&mut open))
        .show(ui, |ui, _| {
            let live = !ui.is_sizing_pass();
            let salt = if live { "ai.jobs.body" } else { "ai.jobs.sizing" };
            let mut cancel = None;
            ui.push_id(salt, |ui| {
                for (job, estimate, state) in &rows {
                    ui.push_id(job, |ui| match state {
                        Ok(()) => {
                            if job_progress(ui, &JobState::Running { percent: None }, estimate.as_ref()) == Some(ProgressAction::Cancel) {
                                cancel = Some(*job);
                            }
                        }
                        Err(ended) => {
                            Text::new(UiLabel::from(ended.clone())).shade(Shade::Muted).automation_key(format!("ai.jobs.{job}")).show(ui);
                        }
                    });
                }
            });
            cancel.filter(|_| live)
        });
    if let Some(job) = shown.inner.flatten() {
        // the same request `ai.cancel` makes: nothing half-done is imported
        if let Err(e) = app.session.execute("ai.cancel", json!({ "job": job })) {
            app.ui.status = e.to_string();
        }
    }
    if !open {
        g.jobs.clear();
    }
}

/// The AI rows of a project item's context menu: (label, `ai.openGenerate` params, key part).
/// A generated item (one with a sidecar) gets Regenerate and Make Variations; a still picture
/// gets Animate…. Each opens Generate… filled in; the person presses Make.
pub(crate) fn item_rows(s: &Session, item: ItemId) -> Vec<(&'static str, Value, &'static str)> {
    let Some(path) = file_of(s, item) else { return Vec::new() };
    let mut rows = Vec::new();
    if filmcraft_ai::sidecar::sidecar_path(&path).is_file() {
        rows.push(("Regenerate", json!({ "item": item.0 }), "ai.regenerate"));
        rows.push(("Make Variations", json!({ "item": item.0, "variations": 4 }), "ai.makeVariations"));
    }
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if filmcraft_media::STILL_EXTENSIONS.contains(&ext.as_str()) {
        let bin = s.project.root.parent_of(item).filter(|b| *b != s.project.root.id).map(|b| b.0);
        rows.push(("Animate…", json!({ "start": path.to_string_lossy(), "bin": bin }), "ai.animate"));
    }
    rows
}
