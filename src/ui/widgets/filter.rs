mod completion;
mod view;
use crate::{
    config::keys::Binding as B,
    i18n::tr,
    query::{
        Query,
        field::{Field, Searchable},
    },
    ui::{FilterAction, PageCtx, layout},
};
use ratatui::{Frame, layout::Rect};

pub struct FilterState<R: 'static> {
    choices: Vec<completion::Choice>,
    suggestion: usize,
    error: Option<usize>,
    rejected: bool,
    pub suggestion_fields: Option<&'static [Field<R>]>,
    text: String,
    query: Query<R>,
    pub draft: Option<super::editor::TextInput>,
}

impl<R> Default for FilterState<R> {
    fn default() -> Self {
        Self {
            choices: Vec::new(),
            suggestion: 0,
            error: None,
            rejected: false,
            suggestion_fields: None,
            text: String::new(),
            query: Query::default(),
            draft: None,
        }
    }
}

impl<R: Searchable> FilterState<R> {
    pub fn regions(&self, area: Rect, status: bool, collapsed: bool) -> [Rect; 4] {
        let show_status = if self.draft.is_some() {
            !layout::desktop(area)
        } else {
            status || !self.is_empty()
        };
        layout::page_regions(area, show_status, collapsed)
    }

    pub fn draw_search(&self, frame: &mut Frame<'_>, ctx: &PageCtx<'_>) -> Option<Rect> {
        if !layout::desktop(frame.area()) {
            return None;
        }
        let area = super::tabs::search_box(frame.area(), ctx);
        super::tabs::search(frame, area, self);
        Some(area)
    }

    pub fn hints(&self, returning: bool) -> Vec<(B, &'static str)> {
        let mut hints = Vec::new();
        if returning {
            hints.push((B::Clear, tr("actions.back")));
        } else if !self.is_empty() {
            hints.push((B::Clear, tr("actions.clear")));
        }
        hints.push((B::Filter, tr("actions.filter")));
        hints
    }

    pub fn set(&mut self, text: String) {
        self.query = Query::new(&text);
        self.text = text;
        self.update(FilterAction::Cancel);
    }

    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
    pub fn matches(&self, row: &R) -> bool {
        self.query.matches(row)
    }

    /// Only committed changes invalidate the page's filtered rows.
    pub fn update(&mut self, action: FilterAction) -> bool {
        self.update_with(action, Query::new)
    }

    pub fn update_with(&mut self, action: FilterAction, compile: fn(&str) -> Query<R>) -> bool {
        use FilterAction::*;
        self.rejected = false;
        match action {
            PreviousSuggestion | NextSuggestion => {
                let count = self.choices.len();
                if count > 0 {
                    self.suggestion = match action {
                        PreviousSuggestion => (self.suggestion + count - 1) % count,
                        _ => (self.suggestion + 1) % count,
                    };
                }
                return false;
            }
            Complete | PickSuggestion(_) => {
                let index = match action {
                    PickSuggestion(index) => index,
                    _ => self.suggestion,
                };
                if let Some(choice) = self.choices.get(index)
                    && let Some(input) = &mut self.draft
                {
                    for c in choice.suffix.chars() {
                        edit_filter(input, crate::ui::TextEdit::Insert(c));
                    }
                }
            }
            Begin => self.draft = Some(self.text.clone().into()),
            Edit(edit) => {
                if let Some(input) = &mut self.draft {
                    edit_filter(input, edit);
                }
            }
            Cancel => self.draft = None,
            Apply => {
                if self.error.is_some() {
                    self.rejected = true;
                    return false;
                }
                if let Some(query) = self.draft.take() {
                    let query = query.into_text();
                    self.query = compile(&query);
                    self.text = query;
                    self.choices.clear();
                    return true;
                }
            }
            Clear if self.is_empty() => {}
            Clear => {
                self.query = Query::default();
                self.text.clear();
                return true;
            }
        }
        self.suggestion = 0;
        self.choices = self.suggestions();
        self.error = self
            .draft
            .as_ref()
            .and_then(|input| Query::<R>::error(input.text()));
        false
    }
}

fn edit_filter(input: &mut super::editor::TextInput, edit: crate::ui::TextEdit) {
    use crate::ui::TextEdit::*;
    let (before, after) = input.parts();
    let outside_quotes = || crate::query::syntax::tokens(before).is_ok();
    match edit {
        Insert('(') if outside_quotes() && after.chars().all(|c| c == ')') => {
            input.edit(edit);
            input.edit(Insert(')'));
            input.edit(Left);
        }
        Insert(')') if outside_quotes() && after.starts_with(')') => input.edit(Right),
        Backspace if outside_quotes() && before.ends_with('(') && after.starts_with(')') => {
            input.edit(Delete);
            input.edit(Backspace);
        }
        _ => input.edit(edit),
    }
}

#[test]
fn edits_only_affect_matches_when_committed() {
    use FilterAction::*;
    let mut state = FilterState::<crate::core::Entry>::default();
    let row = crate::core::Entry {
        change: None,
        name: "worker".into(),
        detail: String::new(),
        status: crate::core::EntryStatus::Native(String::new()),
    };
    assert!(!state.update(Begin));
    assert!(!state.update(Edit(crate::ui::TextEdit::Insert('É'))));
    assert!(state.matches(&row));
    assert!(state.update(Apply));
    assert_eq!(state.text(), "É");
    assert!(!state.matches(&row));

    assert!(!state.update(Begin));
    assert_eq!(state.draft.as_ref().map(|d| d.text()), Some("É"));
    assert!(!state.update(Edit(crate::ui::TextEdit::Backspace)));
    assert!(!state.update(Cancel));
    assert_eq!(state.text(), "É");
    assert!(!state.matches(&row));

    assert!(state.update(Clear));
    assert!(state.matches(&row));
    assert!(!state.update(Clear));
}

#[test]
fn completion_respects_cursor_prefix_and_cancel() {
    use crate::{core::ProcessRow, ui::TextEdit::*};
    use FilterAction::*;
    let mut state = FilterState::<ProcessRow>::default();
    state.set(" Me".into());
    for action in [
        Begin,
        Edit(Left),
        Complete,
        Edit(End),
        PreviousSuggestion,
        Complete,
    ] {
        assert!(!state.update(action));
    }
    assert_eq!(state.draft.as_ref().unwrap().text(), " Memory=");
    state.update(Cancel);
    assert_eq!(state.text(), " Me");
    for action in [Begin, Complete, Edit(Insert('1')), Complete] {
        state.update(action);
    }
    assert_eq!(state.draft.as_ref().unwrap().text(), " Memory>=1MiB");
}

#[test]
fn repeated_fields_offer_each_operator_once() {
    use FilterAction::*;
    let mut state = FilterState::<crate::core::Entry>::default();
    state.set("stat".into());
    state.update(Begin);
    assert_eq!(
        state
            .choices
            .iter()
            .map(|c| c.syntax.as_str())
            .collect::<Vec<_>>(),
        [
            "status:",
            "status=",
            "status!:",
            "status!=",
            "status^=",
            "status$=",
            "status contains ",
            "status not contains ",
            "status startsWith ",
            "status endsWith "
        ]
    );
    state.update(Edit(crate::ui::TextEdit::Insert('中')));
    state.update(Complete);
    assert_eq!(state.draft.as_ref().unwrap().text(), "stat中");
}

#[test]
fn editing_completes_the_current_clause_and_blocks_invalid_commits() {
    use crate::{core::ProcessRow, ui::TextEdit::*};
    use FilterAction::*;
    let mut state = FilterState::<ProcessRow>::default();
    let type_text = |s: &mut FilterState<ProcessRow>, text: &str| {
        for c in text.chars() {
            s.update(Edit(Insert(c)));
        }
    };
    state.update(Begin);
    type_text(&mut state, "(name con");
    state.update(Complete);
    assert_eq!(
        state.draft.as_ref().unwrap().parts(),
        ("(name contains ", ")")
    );
    type_text(&mut state, r#""foo AND (bar)" OR mem"#);
    state.update(Complete);
    type_text(&mut state, "512");
    state.update(Complete);
    type_text(&mut state, ")");
    state.update(Complete);
    type_text(&mut state, "NOT cpu>");
    assert!(!state.update(Apply));
    assert!(state.rejected && state.is_empty());
    type_text(&mut state, "10%");
    assert!(state.update(Apply));
    assert_eq!(
        state.text(),
        r#"(name contains "foo AND (bar)" OR memory>=512MiB) AND NOT cpu>10%"#
    );
    state.update(Begin);
    type_text(&mut state, " || (");
    state.update(Edit(Backspace));
    assert!(state.draft.as_ref().unwrap().text().ends_with(" || "));
    assert!(!state.update(Apply));
    state.update(Cancel);
    assert!(state.text().ends_with("10%"));
}
