use super::{CaptureMode, Category, Draft, Editor, ListState, Outcome, SettingsPage};
use crate::{
    config::{
        editor::CaptureError,
        keys::{self, Binding, Chord, Focus},
    },
    i18n::tr,
};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

impl SettingsPage {
    pub fn new(editor: Editor) -> Self {
        let mut menu: Vec<Category> = Vec::new();
        for (index, group) in editor.groups.iter().enumerate() {
            let rows = (0..group.fields.len()).map(|field| (index, field));
            if group.is_keybindings()
                && let Some(keys) = menu.iter_mut().find(|c| c.name == "keybindings")
            {
                keys.rows.extend(rows);
                continue;
            }
            menu.push(Category {
                name: if group.is_keybindings() {
                    "keybindings".into()
                } else {
                    group.name.clone()
                },
                rows: rows.collect(),
            });
        }
        Self {
            editor,
            menu,
            category: 0,
            categories: ListState::default(),
            row: 0,
            list: ListState::default(),
            draft: None,
            error: None,
        }
    }

    pub fn handle(&mut self, key: KeyEvent) -> Outcome {
        if key.kind == KeyEventKind::Release {
            return Outcome::Stay;
        }
        let chord = Chord::event(key);
        let press = key.kind == KeyEventKind::Press;
        let category = &self.menu[self.category];
        let (group, field_index) = category.rows[self.row];
        let field = &self.editor.groups[group].fields[field_index];
        let count = category.rows.len();
        if let Some(Draft::Capture(mode) | Draft::ConfirmEsc(mode)) = self.draft {
            if !press || matches!(key.code, KeyCode::Modifier(_)) {
                return Outcome::Stay;
            }
            self.error = None;
            let confirming = matches!(self.draft, Some(Draft::ConfirmEsc(_)));
            let chord = match (confirming, key.code, key.modifiers.is_empty()) {
                (false, KeyCode::Esc, true) => {
                    self.draft = Some(Draft::ConfirmEsc(mode));
                    return Outcome::Stay;
                }
                (true, KeyCode::Esc, true) => {
                    self.draft = None;
                    return Outcome::Stay;
                }
                (true, KeyCode::Enter, true) => {
                    self.draft = Some(Draft::Capture(mode));
                    Chord::event(KeyCode::Esc.into())
                }
                (true, _, _) => return Outcome::Stay,
                _ => chord,
            };
            match self.editor.capture(group, field_index, chord, mode) {
                Ok(()) => {
                    self.draft = None;
                    return Outcome::Saved;
                }
                Err(CaptureError::Conflict(path)) => {
                    self.error = Some(msg!(
                        "settings.conflict",
                        key = chord.label(),
                        action = super::field_label(&format!("keybindings.{path}"))
                    ));
                }
                Err(CaptureError::Invalid(reason)) => self.error = Some(tr(reason).to_owned()),
            }
            return Outcome::Stay;
        }
        self.error = None;
        if let Some(Draft::Text(input) | Draft::Choice(input)) = &mut self.draft {
            let plain = key.modifiers.is_empty();
            if plain && key.code == KeyCode::Esc {
                self.draft = None;
                return Outcome::Stay;
            }
            let choices = field.choices();
            if plain && key.code == KeyCode::Enter && press {
                match self.editor.save(group, field_index, input) {
                    Ok(()) => {
                        self.draft = None;
                        return Outcome::Saved;
                    }
                    Err(reason) => self.error = Some(tr(reason).to_owned()),
                }
            } else if !choices.is_empty() {
                let step = match keys::resolve(chord, Focus::SettingsOption) {
                    Some(Binding::PrevOption) => choices.len() - 1,
                    Some(Binding::NextOption) => 1,
                    _ => return Outcome::Stay,
                };
                let index = choices
                    .iter()
                    .position(|v| *v == input)
                    .map_or(0, |i| (i + step) % choices.len());
                *input = choices[index].to_owned();
            } else if (key.modifiers - KeyModifiers::SHIFT).is_empty() {
                match key.code {
                    KeyCode::Backspace => {
                        input.pop();
                    }
                    KeyCode::Char(c) if !c.is_control() => input.push(c),
                    _ => {}
                }
            }
            return Outcome::Stay;
        }

        use Binding::*;
        let shortcut = self.editor.groups[group].is_keybindings();
        match keys::resolve(chord, Focus::Settings) {
            Some(AddShortcut) if shortcut && press => {
                self.draft = Some(Draft::Capture(CaptureMode::Append))
            }
            Some(ResetShortcut) if shortcut && press => {
                match self.editor.reset_shortcut(group, field_index) {
                    Ok(true) => return Outcome::Saved,
                    Ok(false) => return Outcome::Stay,
                    Err(reason) => self.error = Some(tr(reason).to_owned()),
                }
            }
            Some(BackSetting | Settings | Quit) if press => return Outcome::Close,
            Some(action @ (PrevCategory | NextCategory | PrevTab | NextTab)) if press => {
                let len = self.menu.len();
                let back = matches!(action, PrevCategory | PrevTab);
                self.category = (self.category + if back { len - 1 } else { 1 }) % len;
                self.row = 0;
                self.list = ListState::default();
            }
            Some(EditSetting) if press => {
                self.draft = Some(if shortcut {
                    Draft::Capture(CaptureMode::Replace)
                } else if field.choices().is_empty() {
                    Draft::Text(field.text.clone())
                } else {
                    Draft::Choice(field.text.clone())
                });
            }
            Some(Up) => self.row = self.row.saturating_sub(1),
            Some(Down) => self.row = (self.row + 1).min(count - 1),
            Some(Home) => self.row = 0,
            Some(End) => self.row = count - 1,
            _ => {}
        }
        Outcome::Stay
    }
}
