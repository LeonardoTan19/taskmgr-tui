use crate::ui::FilterAction;

#[derive(Default)]
pub struct Filter {
    pub query: String,
    pub draft: Option<String>,
}

impl Filter {
    /// Only committed changes invalidate the page's filtered rows.
    pub fn update(&mut self, action: FilterAction) -> bool {
        use FilterAction::*;
        match action {
            Begin => self.draft = Some(self.query.clone()),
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
                    self.query = query;
                    return true;
                }
            }
            Clear if self.query.is_empty() => {}
            Clear => {
                self.query.clear();
                return true;
            }
        }
        false
    }
}
