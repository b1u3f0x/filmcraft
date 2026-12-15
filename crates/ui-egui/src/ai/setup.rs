//! Settings › AI Integrations › AI services: the person's AI setup, under the agent controls.
//!
//! Top to bottom: the connections (craft-ai's [`ConnectionPanel`], which keeps keys in the craft-ai
//! key stores), FilmCraft's three tools with the model each uses and a Choose… button that opens
//! craft-ai's [`model_picker`], the agent budget (saved to `ai-budget.json` at once, not with OK)
//! and the request history ([`history_view`], collapsed).
//!
//! Only the person changes these. In a pass driven by control input (an agent or script using
//! `ui.click`, `ui.type`, `ui.key`) every control of the section is disabled, so control input can
//! neither type, press nor choose anything here: agents can never grant themselves budget, a
//! connection or consent. A connection test the person started still runs (the panel is polled
//! either way). A budget number that commits in such a pass (a field losing focus as it is
//! disabled) is refused too and the page says so.
//!
//! Automation keys: `settings.ai.connections`, `settings.ai.tool.<id>` (the tool's Choose…),
//! `settings.ai.picker.close`, `settings.ai.budget.images`, `settings.ai.budget.videoSeconds`,
//! `settings.ai.budget.reset`, `settings.ai.budget.daily`, `settings.ai.message`.

use std::time::{SystemTime, UNIX_EPOCH};

use craft::ui::buttons::Button;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Props as _, Show as _};
use craft::ui::display::{Shade, Text};
use craft::ui::runtime::env::Label as UiLabel;
use craft::ui::style::TypeRole;
use craft::ui::text::NumberField;
use craft_ai_client::{ConnectionManager, PickerView, RoleStatus};
use craft_ai_core::HistoryLog;
use craft_ai_egui::{ConnectionPanel, HistoryAction, HistoryViewState, PanelEvent, PickerAction, history_view, model_picker};
use egui::Ui;
use filmcraft_ai::{AiState, Budget, TOOLS};

use crate::FilmcraftApp;

/// What the section keeps between frames, on the session next to the AI state.
#[derive(Default)]
struct SetupUi {
    /// The add-connection panel, or why it could not be opened.
    panel: Option<Result<ConnectionPanel, String>>,
    /// Each tool's model or reason, read when the page is shown (not every frame: a status read
    /// may ask the key store).
    rows: Option<Vec<ToolRow>>,
    /// The open model picker.
    picking: Option<Picking>,
    history: Option<HistoryViewState>,
    /// The history as last read; read again on Refresh or when the page is shown again.
    log: Option<Result<HistoryLog, String>>,
    /// The result of the last action, shown under the section.
    message: String,
    /// The pass the section was last drawn in, to notice the page being shown again.
    last_pass: Option<u64>,
    /// Where the section was last drawn, to tell its widgets' keyboard focus.
    last_rect: Option<egui::Rect>,
}

struct ToolRow {
    id: &'static str,
    /// The model in use, or the reason the tool cannot run.
    state: Result<String, String>,
}

/// The pass being drawn: whether the person (not control input) is at the window, and whether it
/// is the real drawing (not a measuring one).
#[derive(Clone, Copy)]
struct Pass {
    person: bool,
    live: bool,
}

struct Picking {
    tool: &'static str,
    view: Result<PickerView, String>,
}

/// Draws the AI services section. Returns whether anything changed (a budget edit, a model
/// chosen, a connection saved).
pub(crate) fn show(app: &mut FilmcraftApp, ui: &mut Ui) -> bool {
    let person = !app.synthetic_pass;
    let mut setup = std::mem::take(app.session.extensions.get_or_insert_with(SetupUi::default));
    let pass = ui.ctx().cumulative_pass_nr();
    let shown_again = setup.last_pass.is_none_or(|last| pass > last.saturating_add(1));
    if shown_again {
        // shown again after it was away: read the statuses and the history afresh
        setup.rows = None;
        setup.log = None;
    }
    setup.last_pass = Some(pass);
    if !person {
        // a budget field that loses focus this way commits in this pass, which `budget` refuses
        super::release_focus(ui, setup.last_rect);
    }
    let ai = filmcraft_ai::state(&mut app.session);
    if shown_again {
        // what agents spent meanwhile, here or in another FilmCraft process
        ai.budget = Budget::load(&filmcraft_ai::budget_path());
    }
    // The Settings window may draw the page more than once in a pass to measure it, a little off
    // where the real draw lands. Those drawings get their own ids (craft-ai's widgets are plain
    // egui ones, which would clash otherwise) and act on nothing.
    let live = !ui.is_sizing_pass();
    let salt = if live { "settings.ai" } else { "settings.ai.sizing" };
    let at = Pass { person, live };
    // One rule for control input: the whole section is disabled in its passes.
    let shown = ui.push_id(salt, |ui| ui.add_enabled_ui(person, |ui| ui.vertical(|ui| draw(ui, &mut setup, ai, at)).inner).inner);
    if live {
        setup.last_rect = Some(shown.response.rect);
    }
    let changed = shown.inner;
    *app.session.extensions.get_or_insert_with(SetupUi::default) = setup;
    changed
}

fn draw(ui: &mut Ui, s: &mut SetupUi, ai: &mut AiState, at: Pass) -> bool {
    ui.add_space(12.0);
    Text::new(tl!("AI services")).role(TypeRole::Heading).show(ui);
    if let Err(why) = &ai.tools {
        muted(ui, &tlf!("AI is not available: {why}", why = why));
    }
    let mut changed = connections(ui, s, at);
    changed |= tools(ui, s, ai, at);
    changed |= budget(ui, s, ai, at);
    changed |= history(ui, s, ai, at);
    if !s.message.is_empty() {
        Text::new(UiLabel::from(s.message.clone())).shade(Shade::Muted).automation_key("settings.ai.message").show(ui);
    }
    changed
}

fn muted(ui: &mut Ui, text: &str) {
    Text::new(UiLabel::from(text.to_owned())).shade(Shade::Muted).show(ui);
}

fn title(ui: &mut Ui, text: &str) {
    ui.add_space(8.0);
    Text::new(UiLabel::from(text.to_owned())).role(TypeRole::Title).show(ui);
}

/// The sentence for an edit that came as control input.
fn only_the_person() -> String {
    tl!("Only you can change this: changes from AI agents and scripts are ignored.").to_owned()
}

/// The connections: craft-ai's add-connection panel. A saved connection shows in every Craft app.
fn connections(ui: &mut Ui, s: &mut SetupUi, at: Pass) -> bool {
    ui.add_space(8.0);
    Text::new(tl!("Connections")).role(TypeRole::Title).automation_key("settings.ai.connections").show(ui);
    let panel = s.panel.get_or_insert_with(|| ConnectionManager::standard().map(ConnectionPanel::new).map_err(|e| e.message));
    let event = match panel {
        // a measuring drawing only draws: the panel's work (tests, saves) runs in the real one
        Ok(panel) if at.live => ui.push_id("settings.ai.connectionPanel", |ui| panel.show(ui)).inner,
        Ok(panel) => {
            ui.push_id("settings.ai.connectionPanel", |ui| panel.ui(ui));
            None
        }
        Err(why) => {
            muted(ui, &tlf!("Connections can't be opened: {why}", why = why.clone()));
            None
        }
    };
    match event {
        Some(PanelEvent::Saved(_)) => {
            s.message = tl!("Connection saved.").to_owned();
            s.panel = None;
            s.rows = None;
            s.picking = None;
            true
        }
        Some(PanelEvent::Closed) => {
            // Cancel empties the form
            s.panel = None;
            false
        }
        None => false,
    }
}

/// The readable name of a FilmCraft tool.
fn tool_label(id: &str) -> &'static str {
    match id {
        "generate-image" => tl!("Generate pictures"),
        "generate-video" => tl!("Generate video"),
        _ => tl!("Animate picture"),
    }
}

/// The model a tool uses (with its service), or why it can't run.
fn status_of(ai: &AiState, id: &str) -> Result<String, String> {
    match &ai.tools {
        Ok(tools) => match tools.status(id) {
            RoleStatus::Ready(ready) => Ok(tlf!("{model} ({service})", model = ready.model_label, service = ready.connection_label)),
            RoleStatus::Unavailable { reason } => Err(reason),
        },
        Err(why) => Err(tlf!("AI is not available: {why}", why = why)),
    }
}

/// One row per FilmCraft tool, then the picker when one is open.
fn tools(ui: &mut Ui, s: &mut SetupUi, ai: &mut AiState, at: Pass) -> bool {
    title(ui, tl!("AI tools"));
    let rows = s.rows.get_or_insert_with(|| TOOLS.iter().map(|id| ToolRow { id, state: status_of(ai, id) }).collect());
    let mut open = None;
    for row in rows.iter() {
        ui.horizontal(|ui| {
            Text::new(tool_label(row.id)).show(ui);
            match &row.state {
                Ok(model) => {
                    Text::new(UiLabel::from(model.clone())).show(ui);
                }
                Err(reason) => muted(ui, reason),
            }
            let choose = Button::new(tl!("Choose…")).enabled(ai.tools.is_ok()).automation_key(format!("settings.ai.tool.{}", row.id)).show(ui);
            if choose.clicked() && at.live {
                open = Some(row.id);
            }
        });
    }
    if let Some(tool) = open {
        let view = match &ai.tools {
            Ok(tools) => match tools.role(tool) {
                Some(role) => tools.client().picker(&role, &[]).map_err(|e| e.message),
                None => Err(tl!("This tool is not part of the suite yet.").to_owned()),
            },
            Err(why) => Err(why.clone()),
        };
        s.picking = Some(Picking { tool, view });
    }
    picker(ui, s, ai, at)
}

/// The open model picker: a choice is FilmCraft's own for that tool (`AiClient::bind`).
fn picker(ui: &mut Ui, s: &mut SetupUi, ai: &mut AiState, at: Pass) -> bool {
    let Some(picking) = &s.picking else { return false };
    let tool = picking.tool;
    let mut action = None;
    let mut close = false;
    ui.group(|ui| {
        match &picking.view {
            Ok(view) => action = model_picker(ui, view),
            Err(why) => muted(ui, why),
        }
        close = Button::new(tl!("Close")).automation_key("settings.ai.picker.close").show(ui).clicked();
    });
    if !at.live {
        return false;
    }
    if close {
        s.picking = None;
    }
    match action {
        Some(PickerAction::Choose { connection, model }) => {
            let Ok(tools) = &ai.tools else { return false };
            let Some(role) = tools.role(tool) else { return false };
            match tools.client().bind(&role, &connection, &model) {
                Ok(()) => {
                    s.message = tlf!("{tool} now uses the model you chose.", tool = tool_label(tool));
                    s.picking = None;
                    s.rows = None;
                    true
                }
                Err(e) => {
                    s.message = e.message;
                    false
                }
            }
        }
        Some(PickerAction::SetUp(_)) => {
            s.message = tl!("Add the service under Connections above, then choose its model here.").to_owned();
            false
        }
        None => false,
    }
}

/// A typed count: whole, and never below zero.
fn count(value: f64) -> u32 {
    if value.is_finite() && value > 0.0 { value.round().min(f64::from(u32::MAX)) as u32 } else { 0 }
}

/// A number row of the budget.
fn count_field(ui: &mut Ui, label: &str, key: &str, value: u32) -> Option<u32> {
    ui.horizontal(|ui| {
        Text::new(UiLabel::from(label.to_owned())).show(ui);
        let out = NumberField::new(label.to_owned(), Bind::given(Some(f64::from(value))))
            .range(0.0..=f64::from(u32::MAX))
            .step(1.0)
            .whole_only(true)
            // Enter keeps the number, not OK: the budget saves at once and the window stays open
            .submits()
            .automation_key(key.to_owned())
            .show(ui);
        out.edit.events.landed().copied().flatten().map(count)
    })
    .inner
}

/// The agent budget: what scripts and agents may spend, saved to `ai-budget.json` on each change.
/// A change is applied to the file read fresh under its lock (as agents' reservations are), so
/// what another FilmCraft process spent meanwhile is kept.
fn budget(ui: &mut Ui, s: &mut SetupUi, ai: &mut AiState, at: Pass) -> bool {
    title(ui, tl!("Agent budget"));
    muted(ui, tl!("What AI agents and scripts may generate without asking you. What you generate yourself does not count."));
    let mut next: Budget = ai.budget.clone();
    if let Some(n) = count_field(ui, tl!("Pictures"), "settings.ai.budget.images", next.images) {
        next.images = n;
    }
    if let Some(n) = count_field(ui, tl!("Seconds of video"), "settings.ai.budget.videoSeconds", next.video_seconds) {
        next.video_seconds = n;
    }
    muted(ui, &tlf!("Used: {images} pictures, {seconds} s", images = next.used_images, seconds = next.used_video_seconds));
    let mut reset = false;
    if Button::new(tl!("Reset budget")).automation_key("settings.ai.budget.reset").show(ui).clicked() {
        next.reset(filmcraft_ai::today());
        reset = true;
    }
    if let Some(on) =
        Checkbox::new(Bind::given(next.daily_reset)).label(tl!("Reset every day")).automation_key("settings.ai.budget.daily").show(ui).value().copied()
    {
        next.daily_reset = on;
    }
    if next == ai.budget || !at.live {
        return false;
    }
    if !at.person {
        s.message = only_the_person();
        return false;
    }
    let before = ai.budget.clone();
    let today = filmcraft_ai::today();
    let saved = Budget::update(&filmcraft_ai::budget_path(), |b| {
        if next.images != before.images {
            b.images = next.images;
        }
        if next.video_seconds != before.video_seconds {
            b.video_seconds = next.video_seconds;
        }
        if next.daily_reset != before.daily_reset {
            b.daily_reset = next.daily_reset;
        }
        if reset {
            b.reset(today);
        }
    });
    match saved {
        Ok((b, ())) => ai.budget = b,
        Err(e) => s.message = tlf!("The budget could not be saved: {error}", error = e),
    }
    true
}

/// Milliseconds since 1970, for the history's dates.
fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX)).unwrap_or(0)
}

/// The request history of FilmCraft's AI jobs, collapsed until opened.
fn history(ui: &mut Ui, s: &mut SetupUi, ai: &mut AiState, at: Pass) -> bool {
    ui.add_space(8.0);
    let mut action = None;
    egui::CollapsingHeader::new(tl!("History")).id_salt("settings.ai.history").default_open(false).show(ui, |ui| {
        let Ok(tools) = &ai.tools else {
            muted(ui, tl!("AI is not available."));
            return;
        };
        let log = s.log.get_or_insert_with(|| tools.client().history().map_err(|e| e.message));
        match log {
            Ok(log) => {
                let view = s.history.get_or_insert_with(|| HistoryViewState::for_app(filmcraft_ai::APP));
                action = history_view(ui, view, log, now_ms());
            }
            Err(why) => muted(ui, why),
        }
    });
    if !at.live {
        return false;
    }
    match action {
        Some(HistoryAction::Refresh) => s.log = None,
        Some(HistoryAction::Clear) => {
            if let Ok(tools) = &ai.tools
                && let Err(e) = tools.client().clear_history()
            {
                s.message = e.message;
            }
            s.log = None;
        }
        Some(HistoryAction::Export(csv)) => {
            ui.ctx().copy_text(csv);
            s.message = tl!("Copied the history as CSV.").to_owned();
        }
        None => {}
    }
    false
}
