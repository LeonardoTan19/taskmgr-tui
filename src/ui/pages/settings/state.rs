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
            sidebar: Default::default(),
            fields: Default::default(),
            shortcuts: Default::default(),
            field_lines: Vec::new(),
            draft: None,
            error: None,
        }
    }

    fn select_category(&mut self, category: usize) {
        self.category = category;
        self.row = 0;
        self.list = ListState::default();
    }

    pub fn mouse(&mut self, event: crossterm::event::MouseEvent) -> bool {
        if self.shortcuts.advance(event) {
            return true;
        }
        if self.draft.is_some() {
            return false;
        }
        if let Some(hit) = self.sidebar.hit(event, self.category) {
            *self.categories.offset_mut() = hit.offset;
            if hit.index != self.category {
                self.select_category(hit.index);
            }
        } else if let Some(hit) = self
            .fields
            .hit(event, self.list.selected().unwrap_or_default())
        {
            // Section borders in the shortcut editor are not selectable.
            self.row = match self.field_lines.binary_search(&hit.index) {
                Ok(row) => row,
                Err(_) if hit.clicked => return false,
                Err(next) if hit.offset < self.list.offset() => next.saturating_sub(1),
                Err(next) => next.min(self.field_lines.len() - 1),
            };
            *self.list.offset_mut() = hit.offset;
            if hit.clicked {
                self.command(Some(Binding::EditSetting), true);
            }
        } else {
            return false;
        }
        self.error = None;
        true
    }

    pub fn click(&mut self, control: crate::ui::Control) -> Outcome {
        use crate::ui::Control::*;
        self.error = None;
        match control {
            Cancel => self.draft = None,
            Accept => return self.handle(KeyCode::Enter.into()),
            Key(binding) if self.draft.is_none() => return self.command(Some(binding), true),
            Key(binding) => self.choose(Some(binding)),
        }
        Outcome::Stay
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
                self.choose(keys::resolve(chord, Focus::SettingsOption));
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
        self.command(keys::resolve(chord, Focus::Settings), press)
    }

    fn choose(&mut self, binding: Option<Binding>) {
        let Some(Draft::Choice(input)) = &mut self.draft else {
            return;
        };
        let (group, index) = self.menu[self.category].rows[self.row];
        let choices = self.editor.groups[group].fields[index].choices();
        let step = match binding {
            Some(Binding::PrevOption) => choices.len() - 1,
            Some(Binding::NextOption) => 1,
            _ => return,
        };
        let index = choices
            .iter()
            .position(|v| *v == input)
            .map_or(0, |i| (i + step) % choices.len());
        *input = choices[index].to_owned();
    }

    fn command(&mut self, binding: Option<Binding>, press: bool) -> Outcome {
        let category = &self.menu[self.category];
        let (group, field_index) = category.rows[self.row];
        let field = &self.editor.groups[group].fields[field_index];
        let count = category.rows.len();
        use Binding::*;
        let shortcut = self.editor.groups[group].is_keybindings();
        match binding {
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
                self.select_category((self.category + if back { len - 1 } else { 1 }) % len);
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
