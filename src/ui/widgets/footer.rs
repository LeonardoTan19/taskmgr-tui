use super::{data_table::DataTable, filter::FilterState, shortcuts::Shortcuts, status_bar};
use crate::{config::keys::Binding as B, i18n::tr, query::field::Searchable, ui::PageCtx};
use ratatui::{Frame, layout::Rect};

type Action = (B, &'static str);

pub struct Footer {
    pub status: Rect,
    pub keys: Rect,
    pub warning: Option<status_bar::Status>,
    pub toolbar: Option<Rect>,
}

pub struct ListControls<'a, R: 'static, K> {
    pub filter: &'a FilterState<R>,
    pub table: &'a DataTable<K>,
    pub returning: bool,
}

impl Footer {
    pub fn draw(
        self,
        frame: &mut Frame<'_>,
        ctx: &PageCtx<'_>,
        shortcuts: &mut Shortcuts,
        summary: impl FnOnce() -> String,
        actions: &[Action],
    ) {
        status_bar::draw(frame, self.status, ctx.message, self.warning, summary);
        if ctx.confirm.is_none() {
            shortcuts.draw(frame, self.keys, actions, ctx, self.toolbar);
        }
    }

    /// The editor owns both rows. Otherwise the page can use the keys row for confirmation.
    pub fn draw_list<R: Searchable, K: Copy + Eq>(
        mut self,
        frame: &mut Frame<'_>,
        ctx: &PageCtx<'_>,
        shortcuts: &mut Shortcuts,
        controls: ListControls<'_, R, K>,
        summary: impl FnOnce() -> String,
        actions: impl FnOnce(&mut Vec<Action>),
    ) -> Option<Rect> {
        let ListControls {
            filter,
            table,
            returning,
        } = controls;
        let keys = self.keys;
        let search = filter.draw_search(frame, ctx);
        if let Some(input) = &filter.draft {
            shortcuts.editor(frame, self.status, keys, filter, input);
            shortcuts.editor_area = search.unwrap_or(self.status);
            filter.draw_suggestions(frame, shortcuts);
            return None;
        }
        let mut hints = Vec::new();
        if ctx.confirm.is_none() {
            if table.focused.is_some() {
                self.toolbar = None;
                hints.extend([
                    (B::Sort, tr("table.sort.toggle")),
                    (B::ColumnLeft, tr("table.sort.column")),
                    (B::Down, tr("table.sort.first_row")),
                    (B::Clear, tr("actions.back")),
                ]);
            } else {
                hints = filter.hints(returning);
                actions(&mut hints);
            }
        }
        self.draw(
            frame,
            ctx,
            shortcuts,
            || table.hint().unwrap_or_else(summary),
            &hints,
        );
        if ctx.confirm.is_none()
            && let Some(rect) = search
        {
            shortcuts.add(rect, B::Filter);
        }
        Some(keys)
    }
}
