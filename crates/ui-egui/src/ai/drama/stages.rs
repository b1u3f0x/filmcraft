//! The Story and Episodes views.

use craft::ui::contract::{Bind, Props as _, Show as _};
use craft::ui::display::{Shade, Text};
use craft::ui::runtime::env::Label as UiLabel;
use craft::ui::style::TypeRole;
use craft::ui::text::TextField;
use egui::Ui;
use filmcraft_drama::model::{Series, Stage};

use super::Action;

/// Automation keys: `drama.story.idea`, `.script`, `.style`, `.outline`; `drama.episode.<n>.title`,
/// `.hook`, `.text`.
pub(super) fn show(ui: &mut Ui, series: &mut Series, stage: Stage) -> Option<Action> {
    match stage {
        Stage::Story => {
            field(ui, tl!("Idea"), &mut series.source.idea, "drama.story.idea", 3);
            field(ui, tl!("Or paste a script"), &mut series.source.script, "drama.story.script", 4);
            field(ui, tl!("Style"), &mut series.style, "drama.story.style", 1);
            if !series.logline.is_empty() {
                Text::new(UiLabel::from(series.logline.clone())).shade(Shade::Muted).show(ui);
            }
            field(ui, tl!("Outline"), &mut series.source.outline, "drama.story.outline", 8);
        }
        _ => {
            if series.episodes.is_empty() {
                Text::new(tl!("No episodes yet: run this stage.")).shade(Shade::Muted).show(ui);
            }
            for ep in &mut series.episodes {
                Text::new(UiLabel::from(format!("{} {}", tl!("Episode"), ep.number))).role(TypeRole::Heading).show(ui);
                let key = format!("drama.episode.{}", ep.number);
                field(ui, tl!("Title"), &mut ep.title, &format!("{key}.title"), 1);
                field(ui, tl!("Hook"), &mut ep.hook, &format!("{key}.hook"), 1);
                field(ui, tl!("Story"), &mut ep.text, &format!("{key}.text"), 4);
            }
        }
    }
    None
}

/// A labelled text field bound to `value`.
pub(super) fn field(ui: &mut Ui, label: &str, value: &mut String, key: &str, lines: usize) {
    Text::new(UiLabel::from(label.to_owned())).show(ui);
    let f = TextField::new(UiLabel::from(label.to_owned()), Bind::bound(value)).width_chars(48).automation_key(key.to_owned());
    let f = if lines > 1 { f.wraps().lines(lines).max_lines(lines * 3) } else { f };
    f.show(ui);
}
