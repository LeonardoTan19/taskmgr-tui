use super::{Page, PageAction, PageCtx, PageIntent, Tab, chrome};
use crate::config::keys::Binding as B;
use crate::i18n::tr;
use crate::ui::theme::palette;
use crate::{
    collect::{DomainView, SampleState, Snapshot},
    common::clean_name,
    core::{Change, Entry},
    ui::Dialog,
};

use ratatui::{
    Frame,
    layout::{
        Constraint::{Fill, Length, Percentage},
        Layout,
    },
    style::{Color, Style, Stylize},
    text::Line,
    widgets::{Block, Clear, Paragraph, Row, Table, TableState},
};

pub(super) struct Listings([Listing; 3]);
impl Default for Listings {
    fn default() -> Self {
        Self(
            [Tab::Services, Tab::Startup, Tab::Sessions].map(|tab| Listing {
                tab,
                editing: None,
                filter: String::new(),
                visible: Vec::new(),
                cached: None,
                locale: "",
                index: 0,
                selected: None,
                height: 1,
                table: TableState::default(),
                confirm_visible: false,
            }),
        )
    }
}
impl Listings {
    pub fn get(&self, tab: Tab) -> &Listing {
        self.0.iter().find(|p| p.tab == tab).unwrap()
    }
    pub fn get_mut(&mut self, tab: Tab) -> &mut Listing {
        self.0.iter_mut().find(|p| p.tab == tab).unwrap()
    }
}

pub(super) struct Listing {
    tab: Tab,
    pub editing: Option<String>,
    filter: String,
    visible: Vec<usize>,
    locale: &'static str,
    cached: Option<std::sync::Weak<Vec<Entry>>>,
    index: usize,
    selected: Option<(String, String)>,
    height: usize,
    table: TableState,
    pub confirm_visible: bool,
}
impl Listing {
    fn view<'a>(&self, snapshot: &'a Snapshot) -> &'a DomainView<Vec<Entry>> {
        match self.tab {
            Tab::Services => &snapshot.services,
            Tab::Startup => &snapshot.startup,
            Tab::Sessions => &snapshot.sessions,
            _ => unreachable!(),
        }
    }
    fn select(&mut self, index: usize, rows: &[Entry]) {
        self.index = index.min(self.visible.len().saturating_sub(1));
        self.selected = self
            .visible
            .get(self.index)
            .map(|&i| &rows[i])
            .map(|row| (row.name.clone(), row.detail.clone()));
        self.table
            .select(self.selected.as_ref().map(|_| self.index));
    }
}
impl Page for Listing {
    fn on_snapshot(&mut self, ctx: &PageCtx<'_>) {
        let Some(data) = &self.view(ctx.snapshot).data else {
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
        let needle = self.filter.to_lowercase();
        self.visible = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                needle.is_empty()
                    || [&row.name, row.status.label(), &row.detail]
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
    fn focus(&self) -> crate::config::keys::Focus {
        use crate::config::keys::Focus;
        match self.tab {
            Tab::Services => Focus::Services,
            Tab::Startup => Focus::Startup,
            Tab::Sessions => Focus::Sessions,
            _ => unreachable!(),
        }
    }
    fn handle(&mut self, action: PageAction, ctx: &PageCtx<'_>) -> Option<PageIntent> {
        let view = self.view(ctx.snapshot);
        let rows = view.data.as_deref().map_or(&[][..], Vec::as_slice);
        let index = match action {
            PageAction::Filter(edit) => {
                if edit.update(&mut self.editing, &mut self.filter) {
                    self.cached = None;
                    self.selected = None;
                    self.index = 0;
                    self.on_snapshot(ctx);
                }
                return None;
            }
            PageAction::Up => self.index.saturating_sub(1),
            PageAction::Down => self.index + 1,
            PageAction::Home => 0,
            PageAction::End => self.visible.len().saturating_sub(1),
            PageAction::PageUp => self.index.saturating_sub(self.height),
            PageAction::PageDown => self.index + self.height,
            PageAction::Toggle => {
                if view.state != SampleState::Ready {
                    return Some(PageIntent::Notice(tr("listing.wait")));
                }
                return Some(
                    match self
                        .visible
                        .get(self.index)
                        .map(|&i| &rows[i])
                        .and_then(|row| row.change.clone())
                    {
                        Some(change) => PageIntent::Change(change),
                        None => PageIntent::Notice(tr("listing.locked")),
                    },
                );
            }
            _ => return None,
        };
        self.select(index, rows);
        None
    }
    fn draw(&mut self, frame: &mut Frame<'_>, ctx: &PageCtx<'_>) {
        self.confirm_visible = false;
        let area = frame.area();
        if area.width < 26 || area.height < 6 {
            frame.render_widget(tr("dialog.resize"), area);
            return;
        }
        let [title, body, status, footer] =
            Layout::vertical([Length(1), Fill(1), Length(1), Length(1)]).areas(area);
        self.height = body.height.saturating_sub(1) as usize;
        let columns = match self.tab {
            Tab::Services => [
                tr("column.service"),
                tr("column.status"),
                tr("column.description"),
            ],
            Tab::Startup => [tr("column.name"), tr("column.status"), tr("column.source")],
            Tab::Sessions => [
                tr("column.user"),
                tr("column.terminal"),
                tr("column.session"),
            ],
            _ => unreachable!(),
        };
        let view = self.view(ctx.snapshot);
        let rows = view.data.as_deref().map_or(&[][..], Vec::as_slice);
        let position = self.table.selected().map_or(0, |i| i + 1);
        chrome::tabs(
            frame,
            title,
            self.tab,
            ctx.readonly,
            format!("  {position}/{}", self.visible.len()),
        );
        let lines = self.visible.iter().map(|&i| {
            let r = &rows[i];
            Row::new([
                clean_name(&r.name),
                clean_name(r.status.label()),
                clean_name(&r.detail),
            ])
        });
        let widths = if area.width < 54 {
            [Fill(1), Length(12), Length(0)]
        } else {
            [
                Percentage(37),
                Length(if self.tab == Tab::Services { 21 } else { 12 }),
                Fill(1),
            ]
        };
        let table = Table::new(lines, widths)
            .header(Row::new(columns).bold().bg(palette().panel))
            .highlight_symbol("› ")
            .row_highlight_style(Style::new().bg(palette().accent).fg(Color::Black));
        frame.render_stateful_widget(table, body, &mut self.table);
        let text = match view.state {
            SampleState::Pending => tr("listing.loading").into(),
            SampleState::Stopped => tr("health.stopped").into(),
            SampleState::Failed(error) => format!(
                "{error}{}",
                if rows.is_empty() {
                    ""
                } else {
                    tr("listing.last")
                }
            ),
            SampleState::Ready if !self.filter.is_empty() => msg!(
                "filter.list",
                clear = B::Clear.label(),
                filter = self.filter,
                result = if self.visible.is_empty() {
                    tr("listing.no_match")
                } else {
                    ""
                }
            ),
            SampleState::Ready => self.visible.get(self.index).map(|&i| &rows[i]).map_or_else(
                || tr("listing.empty").into(),
                |row| format!("{}  {}", row.name, row.detail),
            ),
        };
        frame.render_widget(
            Paragraph::new(clean_name(ctx.message.unwrap_or(&text))).yellow(),
            status,
        );
        let hint = if ctx.readonly || view.state != SampleState::Ready {
            ""
        } else {
            match self
                .visible
                .get(self.index)
                .map(|&i| &rows[i])
                .and_then(|r| r.change.as_ref())
            {
                Some(Change::Service { start: true, .. }) => tr("key.start"),
                Some(Change::Service { start: false, .. }) => tr("key.stop"),
                Some(Change::Startup { enable: true, .. }) => tr("key.enable"),
                Some(Change::Startup { enable: false, .. }) => tr("key.disable"),
                None => "",
            }
        };
        if let Some(input) = &self.editing {
            chrome::editor(frame, status, footer, input);
            return;
        }
        if ctx.confirm.is_none() {
            chrome::hints(
                frame,
                footer,
                &[
                    (B::Filter.label(), tr("key.filter")),
                    (
                        (if self.tab == Tab::Startup {
                            B::Startup
                        } else {
                            B::Service
                        })
                        .label(),
                        hint,
                    ),
                    (B::PageUp.pair(B::PageDown), tr("key.page")),
                ],
                true,
            );
        }
        if let Some(Dialog::Change(change)) = ctx.confirm {
            let label = change.label();
            let line = Line::from(clean_name(&label));
            if line.width() + 4 > area.width as usize {
                frame.render_widget(tr("dialog.resize"), footer);
                return;
            }
            let [_, popup, _] = Layout::vertical([Fill(1), Length(5), Fill(1)]).areas(area);
            frame.render_widget(Clear, popup);
            frame.render_widget(
                Paragraph::new(vec![line, Line::default(), Line::from(tr("dialog.keys"))])
                    .centered()
                    .block(Block::bordered().title(tr("dialog.title")).yellow()),
                popup,
            );
            self.confirm_visible = true;
        }
    }
}
