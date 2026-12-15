//! The Shot list, Voices and Animatic views of the chosen episode.

use craft::ui::buttons::Button;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Props as _, Show as _};
use craft::ui::display::{Shade, Text};
use craft::ui::runtime::env::Label as UiLabel;
use craft::ui::style::TypeRole;
use craft::ui::text::{NumberField, TextField};
use egui::Ui;
use filmcraft_drama::model::{Series, Stage};

use super::Action;

/// Automation keys: `drama.shot.<n>.type`, `.camera`, `.seconds`, `.line.<i>`;
/// `drama.voices.download`, `drama.voice.<n>.<i>` (play); `drama.animatic.v<k>` (open).
pub(super) fn show(ui: &mut Ui, series: &mut Series, stage: Stage, episode: u32, download: &mut bool) -> Option<Action> {
    let names: Vec<(String, String)> = series.characters.iter().map(|c| (c.id.clone(), c.name.clone())).collect();
    let name_of = |id: &str| names.iter().find(|(i, _)| i == id).map_or_else(|| id.to_owned(), |(_, n)| n.clone());
    let Some(ep) = series.episodes.iter_mut().find(|e| e.number == episode) else {
        Text::new(tl!("No episodes yet.")).shade(Shade::Muted).show(ui);
        return None;
    };
    let mut action = None;
    match stage {
        Stage::ShotList => {
            if ep.scenes.is_empty() {
                Text::new(tl!("No shots yet: run this stage.")).shade(Shade::Muted).show(ui);
            }
            for sc in &mut ep.scenes {
                Text::new(UiLabel::from(format!("{} {}: {}", tl!("Scene"), sc.number, sc.title))).role(TypeRole::Heading).show(ui);
                for sh in &mut sc.shots {
                    let key = format!("drama.shot.{}", sh.number);
                    ui.horizontal(|ui| {
                        Text::new(UiLabel::from(format!("#{}", sh.number))).show(ui);
                        TextField::new(tl!("Type"), Bind::bound(&mut sh.shot_type)).width_chars(12).automation_key(format!("{key}.type")).show(ui);
                        TextField::new(tl!("Camera"), Bind::bound(&mut sh.camera)).width_chars(12).automation_key(format!("{key}.camera")).show(ui);
                        let who: Vec<String> = sh.cast.iter().map(|c| name_of(&c.character)).collect();
                        Text::new(UiLabel::from(who.join(", "))).shade(Shade::Muted).show(ui);
                        let out = NumberField::new(tl!("Seconds").to_owned(), Bind::given(Some(f64::from(sh.seconds))))
                            .range(1.0..=15.0)
                            .step(0.5)
                            .automation_key(format!("{key}.seconds"))
                            .show(ui);
                        if let Some(Some(v)) = out.edit.events.landed().copied() {
                            sh.seconds = v as f32;
                        }
                    });
                    Text::new(UiLabel::from(sh.action.clone())).shade(Shade::Muted).show(ui);
                    for (i, l) in sh.lines.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            Text::new(UiLabel::from(format!("{}:", name_of(&l.speaker)))).show(ui);
                            TextField::new(tl!("Line"), Bind::bound(&mut l.text)).width_chars(40).automation_key(format!("{key}.line.{}", i + 1)).show(ui);
                        });
                    }
                }
            }
        }
        Stage::Voices => {
            Checkbox::new(Bind::bound(download)).label(tl!("Download the natural voices if needed (336 MB)")).automation_key("drama.voices.download").show(ui);
            for sh in ep.scenes.iter().flat_map(|sc| &sc.shots) {
                for (i, l) in sh.lines.iter().enumerate().filter(|(_, l)| !l.text.trim().is_empty()) {
                    ui.horizontal(|ui| {
                        if Button::new(tl!("Play")).automation_key(format!("drama.voice.{}.{}", sh.number, i + 1)).show(ui).clicked() {
                            action = Some(Action::PlayLine(l.speaker.clone(), l.text.clone()));
                        }
                        let length = l.voice_seconds.map_or_else(|| tl!("no voice yet").to_owned(), |s| format!("{s:.1} s"));
                        Text::new(UiLabel::from(format!("{}: {} ({length})", name_of(&l.speaker), l.text))).show(ui);
                    });
                }
            }
        }
        _ => {
            Text::new(tl!("Each build makes a new sequence; earlier versions are never changed.")).shade(Shade::Muted).show(ui);
            for (k, id) in ep.sequences.iter().enumerate() {
                let label = format!("{} v{}", ep.title, k + 1);
                if Button::new(UiLabel::from(label)).automation_key(format!("drama.animatic.v{}", k + 1)).show(ui).clicked() {
                    action = Some(Action::OpenSequence(*id));
                }
            }
        }
    }
    action
}
