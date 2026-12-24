use super::data_table::{DataTable, Heading, Order, TableEvent};
use super::{chrome, filter::FilterState, status_bar};
use crate::{
    collect::DomainView,
    config::keys::Binding as B,
    core::Entry,
    i18n::tr,
    query::{Query, field::Searchable},
    ui::{PageAction, PageCtx, Tab, layout},
};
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

pub struct Columns {
    pub tab: Tab,
    pub labels: [&'static str; 3],
    pub status_width: u16,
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EntryKey {
    Name,
    Status,
    Detail,
    Source,
    Scope,
}

impl ListRow for Entry {
    type Layout = Columns;
    type Key = EntryKey;
    fn compare(a: &Self, b: &Self, order: Order<EntryKey>) -> Ordering {
        use EntryKey::*;
        match order.key {
            Name => order.compare(Some(&a.name), Some(&b.name)),
            Status => order.compare(Some(a.status.label()), Some(b.status.label())),
            Detail => order.compare(
                Some((&a.detail, a.status.native_service())),
                Some((&b.detail, b.status.native_service())),
            ),
            Source => order.compare(
                a.startup_info().map(|i| i.source),
                b.startup_info().map(|i| i.source),
            ),
            Scope => order.compare(
                a.startup_info().map(|i| i.scope),
                b.startup_info().map(|i| i.scope),
            ),
        }
    }
    fn query(text: &str) -> Query<Self> {
        Query::with_text_alias(text, Entry::STATUS, |entry| {
            Some(entry.status.label().into())
        })
    }
    fn is_item(&self) -> bool {
        !matches!(self.status, crate::core::EntryStatus::Missing(_))
    }
    fn same_item(&self, other: &Self) -> bool {
        self.name == other.name
            && self.detail == other.detail
            && self.startup_info().map(|i| (i.source, i.scope))
                == other.startup_info().map(|i| (i.source, i.scope))
    }
    fn summary(&self) -> String {
        format!("{}  {}", self.name, self.detail)
    }
    fn tab(layout: &Columns) -> Tab {
        layout.tab
    }
    fn columns(layout: Columns, width: u16) -> Vec<Column<Entry>> {
        use crate::common::clean_name;
        use EntryKey::*;
        use ratatui::layout::Constraint::{Fill, Length, Percentage};

        let [name, status, detail] = layout.labels.map(tr);
        let narrow = width < 54;
        let name_width = if narrow || layout.tab == Tab::Startup {
            Fill(1)
        } else {
            Percentage(37)
        };
        let status_width = Length(if narrow { 12 } else { layout.status_width });
        let mut columns = vec![
            Column::<Entry>::new(Name, name, name_width, |r, _| clean_name(&r.name)),
            Column::new(Status, status, status_width, |r, _| {
                clean_name(r.status.label())
            }),
        ];
        if narrow {
            return columns;
        }
        if layout.tab == Tab::Startup {
            columns.push(Column::new(Source, detail, Length(14), |r, _| {
                r.startup_info().map_or("—", |i| i.source).into()
            }));
            columns.push(Column::new(
                Scope,
                tr("startup.columns.scope"),
                Length(8),
                |r, _| r.startup_info().map_or("—", |i| i.scope).into(),
            ));
        } else {
            columns.push(Column::new(Detail, detail, Fill(1), |r, _| {
                match r.status.native_service() {
                    Some(native) => {
                        format!("{}  [{}]", clean_name(&r.detail), clean_name(native)).into()
                    }
                    None => clean_name(&r.detail),
                }
            }));
        }
        columns
    }
}

pub struct EntryList<T: ListRow = Entry> {
    pub filter: FilterState<T>,
    pub returning: bool,
    visible: Vec<usize>,
    locale: &'static str,
    cached: Option<std::sync::Weak<Vec<T>>>,
    index: usize,
    selected: Option<T>,
    table: DataTable<T::Key>,
    pub shortcuts: chrome::Shortcuts,
}
impl<T: ListRow> Default for EntryList<T> {
    fn default() -> Self {
        Self {
            filter: Default::default(),
            returning: false,
            visible: Vec::new(),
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
            .filter(|(_, row)| row.is_item() && self.filter.matches(row))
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
        if !layout::fits(area, tab) {
            frame.render_widget(tr("confirmation.resize_or_cancel"), area);
            return None;
        }

        let warning = status_bar::health(view);
        let show_status = self.table.focused.is_some()
            || warning.is_some()
            || ctx.message.is_some()
            || self.filter.draft.is_some()
            || !self.filter.is_empty()
            || self.visible.is_empty()
            || (tab != Tab::Startup && area.width < 54);
        let [title, mut body, status, footer] = layout::regions(area, show_status);

        let rows = view.data.as_deref().map_or(&[][..], Vec::as_slice);
        let (position, count) = self.position();
        chrome::tabs(frame, title, tab, ctx, format!("  {position}/{count}"));
        if let Some(text) = banner {
            frame.render_widget(
                ratatui::widgets::Paragraph::new(text).yellow(),
                Rect { height: 1, ..body },
            );
            body.y += 1;
            body.height -= 1;
        }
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
        if let Some(input) = &self.filter.draft {
            self.shortcuts.editor(frame, status, footer, input);
            return None;
        }

        let selected = self.selected_row(rows);
        status_bar::draw(frame, status, ctx.message, warning, || {
            if let Some(hint) = self.table.hint() {
                return hint;
            }
            if !self.filter.is_empty() {
                return status_bar::filter(self.filter.text(), self.visible.len());
            }
            selected.map_or_else(|| tr("table.empty").into(), ListRow::summary)
        });
        if ctx.confirm.is_none() {
            if self.table.focused.is_some() {
                super::data_table::header_actions(&mut self.shortcuts, frame, footer, ctx);
                return Some(footer);
            }
            let mut hints = vec![(B::Filter, tr("actions.filter"))];

            if self.returning {
                hints.push((B::Clear, tr("actions.back")));
            } else if !self.filter.is_empty() {
                hints.push((B::Clear, tr("actions.clear")));
            }
            hints.extend_from_slice(actions);
            hints.push((B::Header, tr("table.sort.header")));
            hints.push((B::PageUp, tr("actions.page")));
            self.shortcuts.draw(frame, footer, &hints, ctx);
        }
        Some(footer)
    }
}
