use super::{CaptureMode, Category, Draft, Editor, ListState, Outcome, SettingsPage};
use crate::{
    config::{
        editor::CaptureError,
        keys::{Binding, Chord, Focus},
    },
    i18n::tr,
};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

impl SettingsPage {
    pub fn new(editor: Editor) -> Self {
        let mut menu = Vec::new();
        let mut advanced = Category {
            name: "advanced".into(),
            rows: Vec::new(),
        };
        let mut performance_rows = Vec::new();
        for (index, group) in editor.groups.iter().enumerate() {
            if group.is_keybindings() || matches!(group.name.as_str(), "intervals" | "logging") {
                advanced
                    .rows
                    .extend((0..group.fields.len()).map(|field| (index, field)));
            } else if group.name == "history" {
                let mut history_rows = Vec::new();
                for (field, item) in group.fields.iter().enumerate() {
                    if matches!(item.key.as_str(), "points" | "window") {
                        performance_rows.push((index, field));
                    } else {
                        history_rows.push((index, field));
                    }
                }
                if !history_rows.is_empty() {
                    menu.push(Category {
                        name: group.name.clone(),
                        rows: history_rows,
                    });
                }
            } else {
                menu.push(Category {
                    name: group.name.clone(),
                    rows: (0..group.fields.len())
                        .map(|field| (index, field))
                        .collect(),
                });
            }
        }
        if !performance_rows.is_empty() {
            menu.push(Category {
                name: "performance".into(),
                rows: performance_rows,
            });
        }
        menu.sort_by_key(|category| match category.name.as_str() {
            "ui" => 0,
            "performance" => 1,
            "history" => 2,
            "safety" => 3,
            _ => 4,
        });
        menu.push(advanced);
        let unknown_keys = editor.unknown_keys();
        let confirm_unknown = !unknown_keys.is_empty();
        Self {
            unknown_keys,
            confirm_unknown,
            editor,
            menu,
            category: 0,
            categories: ListState::default(),
            row: 0,
            list: ListState::default(),
            sidebar: Default::default(),
            fields: Default::default(),
            shortcuts: Default::default(),
            field_area: Default::default(),
            field_lines: Vec::new(),
            draft: None,
            error: None,
            history_status: None,
            confirm_clear_history: false,
            readonly: false,
        }
    }

    fn select_category(&mut self, category: usize) {
        self.category = category;
        self.row = 0;
        self.list = ListState::default();
    }

    pub fn body_at(&self, x: u16, y: u16) -> Option<ratatui::layout::Rect> {
        if let Some(area) = self.shortcuts.more_at(x, y) {
            return Some(area);
        }
        if self.confirm_unknown || self.confirm_clear_history || self.draft.is_some() {
            return None;
        }
        self.sidebar.row_at(x, y).or_else(|| {
            let hit = self
                .fields
                .row_where(x, y, |i| self.field_lines.binary_search(&i).is_ok())?;
            if hit.width == 1 {
                return Some(hit); // Scrollbar
            }
            self.field_area
                .contains((x, y).into())
                .then(|| hit.intersection(self.field_area))
        })
    }

    pub fn mouse(&mut self, event: crossterm::event::MouseEvent) -> bool {
        if self.shortcuts.advance(event) {
            return true;
        }
        if self.confirm_unknown || self.confirm_clear_history || self.draft.is_some() {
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
            if hit.clicked && !self.field_area.contains((event.column, event.row).into()) {
                return false;
            }
            // Section borders and headings in advanced settings are not selectable.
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

    pub fn control(&mut self, control: crate::ui::Control) -> Outcome {
        use crate::ui::Control::*;
        self.error = None;
        if self.confirm_clear_history {
            return match control {
                Accept => {
                    self.confirm_clear_history = false;
                    Outcome::ClearHistory
                }
                Cancel => {
                    self.confirm_clear_history = false;
                    Outcome::Stay
                }
                Key(_) | Select(_) | Suggestion(_) => Outcome::Stay,
            };
        }
        if self.confirm_unknown {
            return match control {
                Accept => {
                    self.confirm_unknown = false;
                    Outcome::DeleteUnknown
                }
                Cancel => {
                    self.confirm_unknown = false;
                    Outcome::Stay
                }
                Key(_) | Select(_) | Suggestion(_) => Outcome::Stay,
            };
        }
        match control {
            Select(_) | Suggestion(_) => return Outcome::Stay,
            Cancel => self.draft = None,
            Accept => return self.input(KeyCode::Enter.into(), None),
            Key(binding) if self.draft.is_none() => return self.command(Some(binding), true),
            Key(binding) => self.choose(Some(binding)),
        }
        Outcome::Stay
    }

    pub fn focus(&self) -> Option<Focus> {
        if self.confirm_unknown || self.confirm_clear_history {
            return None;
        }
        match self.draft {
            None => Some(Focus::Settings),
            Some(Draft::Choice(_)) => Some(Focus::SettingsOption),
            _ => None,
        }
    }

    pub fn saved(&mut self) {
        self.draft = None;
        self.error = None;
    }

    pub fn unknown_deleted(&mut self) {
        self.unknown_keys.clear();
        self.confirm_unknown = false;
        self.saved();
    }

    pub fn save_error(&mut self, error: CaptureError) {
        self.error = Some(match error {
            CaptureError::Conflict(chord, path) => msg!(
                "settings.shortcuts.conflict",
                key = chord.label(),
                action = super::field_label(&format!("keybindings.{path}"))
            ),
            CaptureError::Invalid(reason) => tr(reason).to_owned(),
        });
    }

    pub fn input(&mut self, key: KeyEvent, binding: Option<Binding>) -> Outcome {
        if key.kind == KeyEventKind::Release {
            return Outcome::Stay;
        }
        let chord = Chord::event(key);
        let press = key.kind == KeyEventKind::Press;
        if self.confirm_clear_history {
            if !press {
                return Outcome::Stay;
            }
            if (key.modifiers - KeyModifiers::SHIFT).is_empty() {
                match key.code {
                    KeyCode::Char('y' | 'Y') => {
                        self.confirm_clear_history = false;
                        return Outcome::ClearHistory;
                    }
                    KeyCode::Char('n' | 'N') | KeyCode::Esc => {
                        self.confirm_clear_history = false;
                        return Outcome::Stay;
                    }
                    _ => {}
                }
            }
            return Outcome::Stay;
        }
        if self.confirm_unknown {
            if !press {
                return Outcome::Stay;
            }
            if (key.modifiers - KeyModifiers::SHIFT).is_empty() {
                match key.code {
                    KeyCode::Char('y' | 'Y') => {
                        self.confirm_unknown = false;
                        return Outcome::DeleteUnknown;
                    }
                    KeyCode::Char('n' | 'N') | KeyCode::Esc => {
                        self.confirm_unknown = false;
                        return Outcome::Stay;
                    }
                    _ => {}
                }
            }
            return Outcome::Stay;
        }
        let category = &self.menu[self.category];
        let (group, field_index) = category.rows[self.row];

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
            return Outcome::Capture(group, field_index, chord, mode);
        }
        self.error = None;
        if let Some(draft) = &mut self.draft {
            let plain = key.modifiers.is_empty();
            if plain && key.code == KeyCode::Esc {
                self.draft = None;
                return Outcome::Stay;
            }
            let save = plain && key.code == KeyCode::Enter && press;
            match draft {
                Draft::Text(input) if save => {
                    return Outcome::Save(group, field_index, input.text().to_owned());
                }
                Draft::Choice(value) if save => {
                    return Outcome::Save(group, field_index, value.clone());
                }
                Draft::Text(input) => {
                    if let Some(edit) = crate::ui::TextEdit::from_key(key) {
                        input.edit(edit);
                    }
                }
                Draft::Choice(_) => self.choose(binding),
                Draft::Capture(_) | Draft::ConfirmEsc(_) => unreachable!(),
            }
            return Outcome::Stay;
        }
        self.command(binding, press)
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
                return Outcome::Reset(group, field_index);
            }
            Some(ClearHistory) if category.name == "history" && press => {
                if self.readonly {
                    self.error = Some(tr("history.clear_readonly").to_owned());
                } else {
                    self.confirm_clear_history = true;
                }
            }
            Some(BackSetting | Settings | Quit) if press => return Outcome::Close,
            Some(action @ (PrevCategory | NextCategory)) if press => {
                let len = self.menu.len();
                let back = action == PrevCategory;
                self.select_category((self.category + if back { len - 1 } else { 1 }) % len);
            }
            Some(EditSetting) if press => {
                self.draft = Some(if shortcut {
                    Draft::Capture(CaptureMode::Replace)
                } else if field.choices().is_empty() {
                    Draft::Text(field.text.clone().into())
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
