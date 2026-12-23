use super::{chrome, data_table, filter::Filter, selection, status_bar};
use crate::{
    collect::{DomainView, SampleState},
    config::keys::Binding as B,
    core::Entry,
    i18n::tr,
    ui::{PageAction, PageCtx, Tab, layout},
};
use ratatui::{Frame, layout::Rect, widgets::TableState};

pub struct Columns {
    pub tab: Tab,
    pub labels: [&'static str; 3],
    pub status_width: u16,
}

pub trait ListRow: Clone {
    type Layout;
    fn same_item(&self, other: &Self) -> bool;
    fn matches(&self, needle: &str) -> bool;
    fn summary(&self) -> String;
    fn tab(layout: &Self::Layout) -> Tab;
    fn render<'a>(
        frame: &mut Frame<'_>,
        body: Rect,
        layout: Self::Layout,
        rows: impl Iterator<Item = &'a Self>,
        state: &mut TableState,
    ) where
        Self: 'a;
}

impl ListRow for Entry {
    type Layout = Columns;
    fn same_item(&self, other: &Self) -> bool {
        self.name == other.name && self.detail == other.detail
    }
    fn matches(&self, needle: &str) -> bool {
        [
            &self.name,
            self.status.label(),
            self.status.native_service().unwrap_or_default(),
            &self.detail,
        ]
        .iter()
        .any(|field| field.to_lowercase().contains(needle))
    }
    fn summary(&self) -> String {
        format!("{}  {}", self.name, self.detail)
    }
    fn tab(layout: &Columns) -> Tab {
        layout.tab
    }
    fn render<'a>(
        frame: &mut Frame<'_>,
        body: Rect,
        layout: Columns,
        rows: impl Iterator<Item = &'a Self>,
        state: &mut TableState,
    ) {
        data_table::draw(
            frame,
            body,
            layout.labels.map(tr),
            layout.status_width,
            rows,
            state,
        );
    }
}

pub struct EntryList<T = Entry> {
    pub filter: Filter,
    visible: Vec<usize>,
    locale: &'static str,
    cached: Option<std::sync::Weak<Vec<T>>>,
    index: usize,
    selected: Option<T>,
    height: usize,
    offset: usize,
    scroll: super::scroll::ScrollArea,
    pub shortcuts: chrome::Shortcuts,
}
impl<T> Default for EntryList<T> {
    fn default() -> Self {
        Self {
            filter: Default::default(),
            visible: Vec::new(),
            locale: "",
            cached: None,
            index: 0,
            selected: None,
            height: 0,
            offset: 0,
            scroll: Default::default(),
            shortcuts: Default::default(),
        }
    }
}

impl<T: ListRow> EntryList<T> {
    fn selected_row<'a>(&self, rows: &'a [T]) -> Option<&'a T> {
        self.visible.get(self.index).and_then(|&i| rows.get(i))
    }
    fn select(&mut self, index: usize, rows: &[T]) {
        self.index = index.min(self.visible.len().saturating_sub(1));
        self.selected = self.selected_row(rows).cloned();
    }
    pub fn selected<'a>(&self, view: &'a DomainView<Vec<T>>) -> Option<&'a T> {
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
            self.select(0, &[]);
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
        let needle = self.filter.query.to_lowercase();
        self.visible = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| needle.is_empty() || row.matches(&needle))
            .map(|(i, _)| i)
            .collect();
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
        if let PageAction::Filter(edit) = action {
            if self.filter.update(edit) {
                self.cached = None;
                self.selected = None;
                self.index = 0;
                self.update(view);
            }
            return;
        }
        if let Some(index) = selection::navigate(
            action,
            self.index,
            self.selected.is_some(),
            self.visible.len(),
            self.height,
        ) {
            self.select(index, view.data.as_deref().map_or(&[][..], Vec::as_slice));
        }
    }

    pub fn mouse(&mut self, event: crossterm::event::MouseEvent) -> bool {
        let Some(hit) = self.scroll.hit(event, self.index) else {
            return false;
        };
        let Some(rows) = self.cached.as_ref().and_then(std::sync::Weak::upgrade) else {
            return false;
        };
        self.offset = hit.offset;
        self.select(hit.index, &rows);
        true
    }

    /// Pages with custom layouts can place just the table in a smaller area.
    pub fn draw_table(
        &mut self,
        frame: &mut Frame<'_>,
        body: Rect,
        rows: &[T],
        columns: T::Layout,
    ) {
        self.height = body.height.saturating_sub(1) as usize;
        self.offset = selection::offset(self.offset, self.index, self.visible.len(), self.height);
        let selected = self.selected.as_ref().map(|_| self.index - self.offset);
        T::render(
            frame,
            super::scroll::ScrollArea::table(body, self.visible.len()),
            columns,
            self.visible
                .iter()
                .skip(self.offset)
                .take(self.height)
                .map(|&i| &rows[i]),
            &mut TableState::default().with_selected(selected),
        );
        self.scroll
            .draw_table(frame, body, self.visible.len(), self.offset);
    }

    /// Return the footer for page-specific overlays unless the editor owns it.
    pub fn draw(
        &mut self,
        frame: &mut Frame<'_>,
        ctx: &PageCtx<'_>,
        view: &DomainView<Vec<T>>,
        columns: T::Layout,
        action: Option<(B, &'static str)>,
    ) -> Option<Rect> {
        let area = frame.area();
        if !layout::fits(area, T::tab(&columns)) {
            frame.render_widget(tr("dialog.resize"), area);
            return None;
        }

        let [title, body, status, footer] = layout::regions(area);

        let rows = view.data.as_deref().map_or(&[][..], Vec::as_slice);
        let position = self.selected.as_ref().map_or(0, |_| self.index + 1);
        chrome::tabs(
            frame,
            title,
            T::tab(&columns),
            ctx.readonly,
            format!("  {position}/{}", self.visible.len()),
        );

        self.draw_table(frame, body, rows, columns);
        if let Some(input) = &self.filter.draft {
            self.shortcuts.editor(frame, status, footer, input);
            return None;
        }

        let selected = self.selected_row(rows);
        status_bar::draw(frame, status, ctx.message, || {
            if let Some(text) = status_bar::health(view) {
                return text;
            }
            if !self.filter.query.is_empty() {
                return status_bar::filter(&self.filter.query, self.visible.is_empty());
            }
            selected.map_or_else(|| tr("listing.empty").into(), ListRow::summary)
        });
        if ctx.confirm.is_none() {
            let mut hints = vec![(B::Filter, tr("key.filter"))];

            if !self.filter.query.is_empty() {
                hints.push((B::Clear, tr("key.clear")));
            }
            if !ctx.readonly
                && view.state == SampleState::Ready
                && let Some((key, hint)) = action
            {
                hints.push((key, tr(hint)));
            }
            hints.push((B::PageUp, tr("key.page")));
            self.shortcuts.draw(frame, footer, &hints, true);
        }
        Some(footer)
    }
}
