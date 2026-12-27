use crate::{
    config::keys::Binding as B,
    i18n::tr,
    query::{Query, field::Searchable},
    ui::{FilterAction, PageCtx, layout},
};
use ratatui::{Frame, layout::Rect};

pub struct FilterState<R> {
    text: String,
    query: Query<R>,
    pub draft: Option<super::editor::TextInput>,
}

impl<R> Default for FilterState<R> {
    fn default() -> Self {
        Self {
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
        super::tabs::search(frame, area, self.text(), self.draft.as_ref());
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
        self.draft = Some(text.into());
        self.update(FilterAction::Apply);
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
        match action {
            Begin => self.draft = Some(self.text.clone().into()),
            Edit(edit) => {
                if let Some(input) = &mut self.draft {
                    input.edit(edit);
                }
            }
            Cancel => self.draft = None,
            Apply => {
                if let Some(query) = self.draft.take() {
                    let query = query.into_text();
                    self.query = compile(&query);
                    self.text = query;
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
        false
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
