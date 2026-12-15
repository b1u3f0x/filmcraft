//! FilmCraft's AI screens (desktop only; the web build has no AI): the AI services section of
//! Settings › AI Integrations ([`setup`]) and the Generate dialog with its progress card
//! ([`generate`]), and the Drama Studio panel ([`drama`]).
//!
//! Both are the person's alone. In a pass driven by control input (an agent or a script using
//! `ui.click`, `ui.type`, `ui.key`) their controls are drawn disabled, and a field of theirs that
//! holds the keyboard gives it up first ([`release_focus`]): agents can neither spend outside
//! their budget, grant consent nor change the setup through the window.

pub(crate) mod drama;
pub(crate) mod generate;
pub(crate) mod setup;

pub(crate) use generate::frame;

/// In a pass of control input, a field inside `area` (where the person-only controls were last
/// drawn) that has the keyboard gives it up before anything is drawn: a disabled egui text field
/// still takes typed text while it has focus.
pub(crate) fn release_focus(ui: &egui::Ui, area: Option<egui::Rect>) {
    let Some(area) = area else { return };
    let Some(focused) = ui.memory(|m| m.focused()) else { return };
    if ui.ctx().read_response(focused).is_some_and(|r| area.intersects(r.rect)) {
        ui.memory_mut(|m| m.surrender_focus(focused));
    }
}
