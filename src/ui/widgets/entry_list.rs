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

#[derive(Default)]
pub struct EntryList {
    pub filter: Filter,
    visible: Vec<usize>,
    locale: &'static str,
    cached: Option<std::sync::Weak<Vec<Entry>>>,
    index: usize,
    selected: Option<(String, String)>,
    height: usize,
    offset: usize,
    scroll: super::scroll::ScrollArea,
    pub shortcuts: chrome::Shortcuts,
}
impl EntryList {
    fn selected_row<'a>(&self, rows: &'a [Entry]) -> Option<&'a Entry> {
        self.visible.get(self.index).and_then(|&i| rows.get(i))
    }
    fn select(&mut self, index: usize, rows: &[Entry]) {
        self.index = index.min(self.visible.len().saturating_sub(1));
        self.selected = self
            .selected_row(rows)
            .map(|row| (row.name.clone(), row.detail.clone()));
    }
    pub fn selected<'a>(&self, view: &'a DomainView<Vec<Entry>>) -> Option<&'a Entry> {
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
    pub fn update(&mut self, view: &DomainView<Vec<Entry>>) {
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
            .filter(|(_, row)| {
                needle.is_empty()
                    || [
                        &row.name,
                        row.status.label(),
                        row.status.native_service().unwrap_or_default(),
                        &row.detail,
                    ]
                    .iter()
                    .any(|field| field.to_lowercase().contains(&needle))
            })
            .map(|(i, _)| i)
            .collect();
        let index = self
            .selected
            .as_ref()
            .and_then(|(name, detail)| {
                self.visible
                    .iter()
                    .position(|&i| rows[i].name == *name && rows[i].detail == *detail)
            })
            .unwrap_or(self.index);
        self.select(index, rows);
    }

    pub fn handle(&mut self, action: PageAction, view: &DomainView<Vec<Entry>>) {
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
        rows: &[Entry],
        columns: Columns,
    ) {
        self.height = body.height.saturating_sub(1) as usize;
        self.offset = selection::offset(self.offset, self.index, self.visible.len(), self.height);
        let selected = self.selected.as_ref().map(|_| self.index - self.offset);
        data_table::draw(
            frame,
            super::scroll::ScrollArea::table(body, self.visible.len()),
            columns.labels.map(tr),
            columns.status_width,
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
        view: &DomainView<Vec<Entry>>,
        columns: Columns,
        action: Option<(B, &'static str)>,
    ) -> Option<Rect> {
        let area = frame.area();
        if !layout::fits(area, columns.tab) {
            frame.render_widget(tr("dialog.resize"), area);
            return None;
        }

        let [title, body, status, footer] = layout::regions(area);

        let rows = view.data.as_deref().map_or(&[][..], Vec::as_slice);
        let position = self.selected.as_ref().map_or(0, |_| self.index + 1);
        chrome::tabs(
            frame,
            title,
            columns.tab,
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
            selected.map_or_else(
                || tr("listing.empty").into(),
                |row| format!("{}  {}", row.name, row.detail),
            )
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
