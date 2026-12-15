//! The Cast and References views.

use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Entry, Props as _, Show as _};
use craft::ui::display::{Shade, Text};
use craft::ui::pickers::Select;
use craft::ui::runtime::env::Label as UiLabel;
use craft::ui::style::TypeRole;
use craft::ui::text::NumberField;
use egui::Ui;
use filmcraft_drama::RefTarget;
use filmcraft_drama::model::{Pick, Series, Stage};
use filmcraft_drama::stages::references::What;

use super::stages::field;
use super::{Action, CANDIDATES, Run};

/// Automation keys: `drama.character.<id>.look`, `.voice`, `.preview`, `.save`;
/// `drama.location.<id>.description`, `.save`; `drama.library.<entry>.use`;
/// `drama.references.cap`, `drama.references.<character>` (that character only),
/// `drama.pick.<character>.<outfit>.<n>`, `drama.undo.<character>.<outfit>`,
/// `drama.pick.location.<id>.<n>`, `drama.undo.location.<id>`.
pub(super) fn show(ui: &mut Ui, series: &mut Series, stage: Stage, voices: &[(String, String)], library: Option<&[(String, String)]>) -> Option<Action> {
    if stage == Stage::Cast { cast(ui, series, voices, library) } else { references(ui, series) }
}

fn cast(ui: &mut Ui, series: &mut Series, voices: &[(String, String)], library: Option<&[(String, String)]>) -> Option<Action> {
    let mut action = None;
    for c in &mut series.characters {
        let key = format!("drama.character.{}", c.id);
        Text::new(UiLabel::from(c.name.clone())).role(TypeRole::Heading).show(ui);
        if !c.intro.is_empty() {
            Text::new(UiLabel::from(c.intro.clone())).shade(Shade::Muted).show(ui);
        }
        field(ui, tl!("Look (always the same)"), &mut c.fixed_look, &format!("{key}.look"), 2);
        for o in &mut c.outfits {
            field(ui, &format!("{}: {}", tl!("Outfit"), o.name), &mut o.look, &format!("{key}.outfit.{}", o.name), 1);
        }
        ui.horizontal(|ui| {
            let entries: Vec<_> = voices.iter().map(|(id, name)| Entry::new(id.clone(), name.clone()).key(id.clone())).collect();
            if let Some(v) =
                Select::new(tl!("Voice"), Bind::given(c.voice.voice.clone()), &entries).automation_key(format!("{key}.voice")).show(ui).value().cloned()
            {
                c.voice.voice = v;
            }
            if Button::new(tl!("Preview")).automation_key(format!("{key}.preview")).show(ui).clicked() {
                action = Some(Action::PreviewVoice(c.id.clone()));
            }
            if Button::new(tl!("Save to Library")).automation_key(format!("{key}.save")).show(ui).clicked() {
                action = Some(Action::Library("saveCharacter", c.id.clone()));
            }
        });
    }
    if !series.locations.is_empty() {
        Text::new(tl!("Locations")).role(TypeRole::Heading).show(ui);
    }
    for l in &mut series.locations {
        let key = format!("drama.location.{}", l.id);
        field(ui, &l.name.clone(), &mut l.description, &format!("{key}.description"), 2);
        if Button::new(tl!("Save to Library")).automation_key(format!("{key}.save")).show(ui).clicked() {
            action = Some(Action::Library("saveLocation", l.id.clone()));
        }
    }
    if !series.props.is_empty() {
        Text::new(tl!("Props")).role(TypeRole::Heading).show(ui);
        for p in &mut series.props {
            field(ui, &p.name.clone(), &mut p.description, &format!("drama.prop.{}", p.id), 1);
        }
    }
    if let Some(entries) = library.filter(|e| !e.is_empty()) {
        Text::new(tl!("Add from Library")).role(TypeRole::Heading).show(ui);
        for (id, name) in entries {
            if Button::new(UiLabel::from(name.clone())).automation_key(format!("drama.library.{id}.use")).show(ui).clicked() {
                action = Some(Action::Library("use", id.clone()));
            }
        }
    }
    action
}

/// One target's candidates as buttons (the chosen one marked) and Undo.
fn picks(ui: &mut Ui, label: String, pick: &Pick, key: &str, target: &RefTarget) -> Option<Action> {
    let mut action = None;
    ui.horizontal_wrapped(|ui| {
        Text::new(UiLabel::from(label)).show(ui);
        if pick.candidates.is_empty() {
            Text::new(tl!("no pictures yet")).shade(Shade::Muted).show(ui);
        }
        for (i, path) in pick.candidates.iter().enumerate() {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let mark = if pick.chosen == Some(i) { "✓ " } else { "" };
            if Button::new(UiLabel::from(format!("{mark}{name}"))).automation_key(format!("drama.pick.{key}.{}", i + 1)).show(ui).clicked() {
                action = Some(Action::Pick(target.clone(), Some(i)));
            }
        }
        if Button::new(tl!("Undo")).enabled(!pick.history.is_empty()).automation_key(format!("drama.undo.{key}")).show(ui).clicked() {
            action = Some(Action::UndoPick(target.clone()));
        }
    });
    action
}

fn references(ui: &mut Ui, series: &mut Series) -> Option<Action> {
    let targets = series.characters.iter().map(|c| c.outfits.len()).sum::<usize>() + series.locations.len();
    let n = targets as u32 * CANDIDATES;
    let cap = tlf!("{n} pictures; {left} left in this series' cap", n = n, left = series.cap.images_left());
    Text::new(UiLabel::from(cap)).automation_key("drama.references.cap").show(ui);
    ui.horizontal(|ui| {
        let images = NumberField::new(tl!("Pictures cap").to_owned(), Bind::given(Some(f64::from(series.cap.images))))
            .range(0.0..=1000.0)
            .step(1.0)
            .automation_key("drama.cap.images")
            .show(ui);
        if let Some(Some(v)) = images.edit.events.landed().copied() {
            series.cap.images = v.round() as u32;
        }
        let seconds = NumberField::new(tl!("Video seconds cap").to_owned(), Bind::given(Some(f64::from(series.cap.video_seconds))))
            .range(0.0..=3600.0)
            .step(10.0)
            .automation_key("drama.cap.seconds")
            .show(ui);
        if let Some(Some(v)) = seconds.edit.events.landed().copied() {
            series.cap.video_seconds = v.round() as u32;
        }
        let used = tlf!("{n} used", n = series.cap.used_images);
        Text::new(UiLabel::from(used)).shade(Shade::Muted).show(ui);
        if Button::new(tl!("Reset the count")).automation_key("drama.cap.reset").show(ui).clicked() {
            series.cap.used_images = 0;
            series.cap.used_video_seconds = 0;
        }
    });
    Text::new(tl!("The pictures are also in the project's Drama bin, where you can look at them.")).shade(Shade::Muted).show(ui);
    let mut action = None;
    for c in &series.characters {
        ui.horizontal(|ui| {
            Text::new(UiLabel::from(c.name.clone())).role(TypeRole::Heading).show(ui);
            let one = tlf!("Make for {name} only ({n} pictures)", name = c.name, n = c.outfits.len() as u32 * CANDIDATES);
            if Button::new(UiLabel::from(one)).automation_key(format!("drama.references.{}", c.id)).show(ui).clicked() {
                action = Some(Action::Run(Run::References(What::Character(c.id.clone()))));
            }
        });
        for o in &c.outfits {
            let target = RefTarget::Outfit { character: c.id.clone(), outfit: o.name.clone() };
            if let Some(a) = picks(ui, o.name.clone(), &o.reference, &format!("{}.{}", c.id, o.name), &target) {
                action = Some(a);
            }
        }
    }
    for l in &series.locations {
        let target = RefTarget::Plate { location: l.id.clone() };
        if let Some(a) = picks(ui, l.name.clone(), &l.plate, &format!("location.{}", l.id), &target) {
            action = Some(a);
        }
    }
    action
}
