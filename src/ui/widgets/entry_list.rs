mod endpoint;
mod entry;
use super::data_table::{DataTable, Heading, Order, TableEvent};
use super::{
    filter::FilterState,
    footer::{Footer, ListControls},
    shortcuts, status_bar, tabs,
};
use crate::{
    collect::DomainView,
    config::keys::Binding as B,
    core::Entry,
    i18n::tr,
    query::{Query, field::Searchable},
    ui::{PageAction, PageCtx, Tab},
};
pub use entry::Columns;
use ratatui::{
    Frame,
    layout::{Constraint, Rect},
    style::Stylize,
    widgets::Row,
};
use std::borrow::Cow;
use std::cmp::Ordering;

pub struct Column<R: ListRow> {
    heading: Heading<R::Key>,
    cell: fn(&R, Constraint) -> Cow<'_, str>,
}

impl<R: ListRow> Column<R> {
    pub fn new(
        key: R::Key,
        title: &'static str,
        width: Constraint,
        cell: fn(&R, Constraint) -> Cow<'_, str>,
    ) -> Self {
        Self {
            heading: Heading {
                key,
                title,
                width,
                numeric: false,
                descending: false,
            },
            cell,
        }
    }
}

pub trait ListRow: Clone + Searchable {
    type Layout;
    fn query(text: &str) -> Query<Self> {
        Query::new(text)
    }
    fn is_item(&self) -> bool {
        true
    }
    fn same_item(&self, other: &Self) -> bool;
    fn summary(&self) -> String;
    fn tab(layout: &Self::Layout) -> Tab;
    type Key: Copy + Eq;
    fn columns(layout: Self::Layout, width: u16) -> Vec<Column<Self>>;
    fn compare(a: &Self, b: &Self, order: Order<Self::Key>) -> Ordering;
}

pub struct EntryList<T: ListRow = Entry> {
    pub filter: FilterState<T>,
    pub returning: bool,
    visible: Vec<usize>,
    row_filter: Option<fn(&T) -> bool>,
    locale: &'static str,
    cached: Option<std::sync::Weak<Vec<T>>>,
    index: usize,
    selected: Option<T>,
    table: DataTable<T::Key>,
    pub shortcuts: shortcuts::Shortcuts,
}
impl<T: ListRow> Default for EntryList<T> {
    fn default() -> Self {
        Self {
            filter: Default::default(),
            returning: false,
            visible: Vec::new(),
            row_filter: None,
            locale: "",
            cached: None,
            index: 0,
            selected: None,
            table: Default::default(),
            shortcuts: Default::default(),
        }
    }
}

impl<T: ListRow> EntryList<T> {
    pub fn set_row_filter(&mut self, filter: Option<fn(&T) -> bool>) {
        self.row_filter = filter;
        self.cached = None;
    }

    pub fn has_row_filter(&self) -> bool {
        self.row_filter.is_some()
    }

    pub fn position(&self) -> (usize, usize) {
        (
            self.visible.get(self.index).map_or(0, |_| self.index + 1),
            self.visible.len(),
        )
    }
    fn selected_row<'a>(&self, rows: &'a [T]) -> Option<&'a T> {
        self.visible.get(self.index).and_then(|&i| rows.get(i))
    }
    fn select(&mut self, index: usize, rows: &[T]) {
        self.index = index.min(self.visible.len().saturating_sub(1));
        self.selected = self.selected_row(rows).cloned();
    }
    pub fn selected<'a>(&self, view: &'a DomainView<Vec<T>>) -> Option<&'a T> {
        if self.table.focused.is_some() {
            return None;
        }
        let data = view.data.as_ref()?;
        if !self
            .cached
            .as_ref()?
            .ptr_eq(&std::sync::Arc::downgrade(data))
        {
            return None;
        }
        self.selected_row(data)
    }
    pub fn update(&mut self, view: &DomainView<Vec<T>>) {
        let Some(data) = &view.data else {
            self.visible.clear();
            self.cached = None;
            // Keep the last identity until a new sample can reconcile it.
            return;
        };
        let key = std::sync::Arc::downgrade(data);
        if self.locale == crate::i18n::locale()
            && self.cached.as_ref().is_some_and(|old| old.ptr_eq(&key))
        {
            return;
        }
        self.cached = Some(key);
        self.locale = crate::i18n::locale();
        let rows = data.as_slice();
        self.visible = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                row.is_item()
                    && self.row_filter.is_none_or(|keep| keep(row))
                    && self.filter.matches(row)
            })
            .map(|(i, _)| i)
            .collect();
        self.sort_and_restore(rows);
    }

    fn sort_and_restore(&mut self, rows: &[T]) {
        if let Some(order) = self.table.order {
            self.visible
                .sort_unstable_by(|&a, &b| T::compare(&rows[a], &rows[b], order).then(a.cmp(&b)));
        }
        let index = self
            .selected
            .as_ref()
            .and_then(|selected| {
                self.visible
                    .iter()
                    .position(|&i| rows[i].same_item(selected))
            })
            .unwrap_or(self.index);
        self.select(index, rows);
    }

    pub fn handle(&mut self, action: PageAction, view: &DomainView<Vec<T>>) {
        if let Some(event) = self.table.handle(
            action,
            self.index,
            self.selected.is_some(),
            self.visible.len(),
        ) {
            if let Some(rows) = &view.data {
                self.apply(event, rows);
            }
            return;
        }
        if let PageAction::Filter(edit) = action
            && self.filter.update_with(edit, T::query)
        {
            self.cached = None;
            self.selected = None;
            self.index = 0;
            self.update(view);
        }
    }

    pub fn input(
        &self,
        focus: crate::config::keys::Focus,
        confirming: bool,
    ) -> crate::ui::PageInput<'_> {
        crate::ui::PageInput::table(
            &self.shortcuts,
            &self.table,
            focus,
            self.filter.draft.is_some(),
            confirming,
        )
    }
    pub fn header_at(&self, x: u16, y: u16) -> Option<Rect> {
        super::input::Regions::at(&self.table, x, y)
    }

    fn apply(&mut self, event: TableEvent, rows: &[T]) {
        match event {
            TableEvent::Sort => self.sort_and_restore(rows),
            TableEvent::Select { index, .. } => self.select(index, rows),
            TableEvent::Focus => {}
        }
    }

    pub fn mouse(&mut self, event: crossterm::event::MouseEvent) -> bool {
        let Some(event) = self.table.mouse(event, self.index) else {
            return false;
        };
        if let Some(rows) = self.cached.as_ref().and_then(std::sync::Weak::upgrade) {
            self.apply(event, &rows);
        }
        true
    }

    /// Render only the table so an embedded list can keep its own page controls.
    pub fn draw_table(
        &mut self,
        frame: &mut Frame<'_>,
        body: Rect,
        rows: &[T],
        columns: T::Layout,
    ) {
        let count = self.visible.len();
        let (area, range, selected) =
            self.table
                .viewport(frame, body, count, self.index, self.selected.is_some());
        let columns = T::columns(columns, area.width);
        let lines = self.visible[range]
            .iter()
            .map(|&i| Row::new(columns.iter().map(|c| (c.cell)(&rows[i], c.heading.width))));
        self.table.draw(
            frame,
            area,
            columns.iter().map(|c| c.heading),
            lines,
            selected,
        );
    }

    /// Return the footer for page-specific overlays unless the editor owns it.
    pub fn draw(
        &mut self,
        frame: &mut Frame<'_>,
        ctx: &PageCtx<'_>,
        view: &DomainView<Vec<T>>,
        columns: T::Layout,
        actions: &[(B, &'static str)],
        banner: Option<String>,
    ) -> Option<Rect> {
        let area = frame.area();
        let tab = T::tab(&columns);

        let warning = status_bar::health(view);
        let show_status = self.table.focused.is_some()
            || warning.is_some()
            || ctx.message.is_some()
            || self.visible.is_empty()
            || (tab != Tab::Startup && area.width < 54);
        let [title, mut body, status, footer] =
            self.filter
                .regions(area, show_status, ctx.sidebar_collapsed);

        let rows = view.data.as_deref().map_or(&[][..], Vec::as_slice);
        let (position, count) = self.position();
        tabs::draw_underlined_title(frame, title, tab, ctx, format!("  {position}/{count}"));
        if let Some(text) = banner {
            frame.render_widget(
                ratatui::widgets::Paragraph::new(text).yellow(),
                Rect { height: 1, ..body },
            );
            body.y += 1;
            body.height -= 1;
        }
        self.draw_table(frame, body, rows, columns);
        let selected = self.selected_row(rows);
        Footer {
            status,
            keys: footer,
            warning,
            toolbar: None,
        }
        .draw_list(
            frame,
            ctx,
            &mut self.shortcuts,
            ListControls {
                filter: &self.filter,
                table: &self.table,
                returning: self.returning,
            },
            || {
                if !self.filter.is_empty() {
                    return status_bar::filter(self.filter.text(), self.visible.len());
                }
                selected.map_or_else(|| tr("table.empty").into(), ListRow::summary)
            },
            |hints| {
                hints.extend_from_slice(actions);
                hints.push((B::Header, tr("table.sort.header")));
                hints.push((B::PageUp, tr("actions.page")));
            },
        )
    }
}
