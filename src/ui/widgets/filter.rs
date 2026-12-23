use crate::{
    query::{Query, field::Searchable},
    ui::FilterAction,
};

pub struct FilterState<R> {
    text: String,
    query: Query<R>,
    pub draft: Option<String>,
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
    #[cfg(any(test, feature = "bench"))]
    pub fn set(&mut self, text: String) {
        self.draft = Some(text);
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
            Begin => self.draft = Some(self.text.clone()),
            Input(c) => {
                if let Some(s) = &mut self.draft {
                    s.push(c);
                }
            }
            Erase => {
                if let Some(s) = &mut self.draft {
                    s.pop();
                }
            }
            Cancel => self.draft = None,
            Apply => {
                if let Some(query) = self.draft.take() {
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
    assert!(!state.update(Input('É')));
    assert!(state.matches(&row));
    assert!(state.update(Apply));
    assert_eq!(state.text(), "É");
    assert!(!state.matches(&row));

    assert!(!state.update(Begin));
    assert_eq!(state.draft.as_deref(), Some("É"));
    assert!(!state.update(Erase));
    assert!(!state.update(Cancel));
    assert_eq!(state.text(), "É");
    assert!(!state.matches(&row));

    assert!(state.update(Clear));
    assert!(state.matches(&row));
    assert!(!state.update(Clear));
}
