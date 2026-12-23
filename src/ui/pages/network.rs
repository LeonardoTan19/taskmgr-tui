use crate::ui::widgets::entry_list::{EntryList, ListRow};
use crate::{
    config::keys::Focus,
    ui::{Page, PageAction, PageCtx, PageIntent},
};
#[derive(Default)]
pub(super) struct NetworkPage {
    list: EntryList<EndpointRow>,
}

impl Page for NetworkPage {
    fn shortcut(&self, x: u16, y: u16) -> Option<crate::ui::Control> {
        self.list.shortcuts.at(x, y)
    }
    fn advance_footer(&mut self, event: crossterm::event::MouseEvent) -> bool {
        self.list.shortcuts.advance(event)
    }
    fn mouse(&mut self, event: crossterm::event::MouseEvent) -> bool {
        self.list.mouse(event)
    }
    fn focus(&self) -> Focus {
        Focus::ReadOnlyList
    }
    fn editing(&self) -> bool {
        self.list.filter.draft.is_some()
    }

    fn on_snapshot(&mut self, ctx: &PageCtx<'_>) {
        self.list.update(&ctx.snapshot.endpoints);
    }
    fn handle(&mut self, action: PageAction, ctx: &PageCtx<'_>) -> Option<PageIntent> {
        let view = &ctx.snapshot.endpoints;

        self.list.handle(action, view);
        None
    }
    fn draw(&mut self, frame: &mut ratatui::Frame<'_>, ctx: &PageCtx<'_>) {
        self.list
            .draw(frame, ctx, &ctx.snapshot.endpoints, (), None);
    }
}

use crate::{
    common::clean_name,
    core::{EndpointRow, Protocol},
    i18n::tr,
    ui::{Tab, theme::palette},
};
use ratatui::{
    Frame,
    layout::{Constraint, Rect},
    style::{Color, Style, Stylize},
    widgets::{Row, Table, TableState},
};
use std::net::SocketAddr;

fn address(addr: SocketAddr, width: u16) -> String {
    let text = addr.to_string();
    let width = usize::from(width);
    if text.len() <= width {
        return text;
    }
    // SocketAddr is ASCII. Keep the port visible even for long IPv6 addresses.
    let suffix = format!(":{}", addr.port());
    let prefix = width.saturating_sub(suffix.len() + 1);
    format!("{}…{suffix}", &text[..prefix])
}

impl EndpointRow {
    fn protocol_label(&self) -> &'static str {
        match self.protocol {
            Protocol::Tcp => "TCP",
            Protocol::Udp => "UDP",
        }
    }
    fn process_name(&self) -> &str {
        self.owner
            .as_ref()
            .and_then(|o| o.name.as_deref())
            .unwrap_or("?")
    }
    fn pid(&self) -> String {
        self.owner
            .as_ref()
            .map_or_else(|| "?".into(), |o| o.pid.to_string())
    }
}

#[derive(Clone, Copy)]
enum Column {
    Protocol,
    Local(u16),
    Remote(u16),
    State,
    Pid,
    Process,
}

impl Column {
    fn layout(width: u16) -> Vec<(Self, &'static str, Constraint)> {
        use Constraint::{Fill, Length};
        let mut columns = Vec::with_capacity(6);
        let full = width >= 96;
        let remote = width >= 72;
        let state = width >= 54;
        // Reserve space for the selection marker, gaps, PID and process name.
        let address_width = match width {
            0..=53 => width.saturating_sub(23).max(7),
            54..=71 => width - 33,
            72..=95 => ((width - 37) / 2).min(23),
            _ => ((width - 49) / 2).min(53),
        };
        columns.push((Self::Protocol, tr("column.protocol"), Length(5)));
        columns.push((
            Self::Local(address_width),
            tr("column.local"),
            Length(address_width),
        ));
        if remote {
            columns.push((
                Self::Remote(address_width),
                tr("column.peer"),
                Length(address_width),
            ));
        }
        if state {
            columns.push((
                Self::State,
                tr("column.tcp_state"),
                Length(if full { 14 } else { 11 }),
            ));
        }
        columns.push((Self::Pid, "PID", Length(if full { 10 } else { 7 })));
        columns.push((Self::Process, tr("column.process"), Fill(1)));
        columns
    }

    fn value(self, row: &EndpointRow) -> String {
        match self {
            Self::Protocol => row.protocol_label().into(),
            Self::Local(width) => address(row.local, width),
            Self::Remote(width) => row
                .remote
                .map(|addr| address(addr, width))
                .unwrap_or_default(),
            Self::State => row.tcp_state.unwrap_or_default().into(),
            Self::Pid => row.pid(),
            Self::Process => clean_name(row.process_name()).into_owned(),
        }
    }
}

impl ListRow for EndpointRow {
    type Layout = ();
    fn tab(_: &()) -> Tab {
        Tab::Network
    }
    fn same_item(&self, other: &Self) -> bool {
        self.protocol == other.protocol
            && self.local == other.local
            && self.remote == other.remote
            && self.owner.as_ref().map(|o| o.pid) == other.owner.as_ref().map(|o| o.pid)
    }
    fn matches(&self, needle: &str) -> bool {
        self.summary().to_lowercase().contains(needle)
    }
    fn summary(&self) -> String {
        format!(
            "{} {}  {}  {}  {} {}",
            self.protocol_label(),
            self.local,
            self.remote.map(|r| r.to_string()).unwrap_or_default(),
            self.tcp_state.unwrap_or_default(),
            self.pid(),
            self.process_name()
        )
    }
    fn render<'a>(
        frame: &mut Frame<'_>,
        body: Rect,
        _: (),
        rows: impl Iterator<Item = &'a Self>,
        state: &mut TableState,
    ) {
        let columns = Column::layout(body.width);
        let header = Row::new(columns.iter().map(|(_, title, _)| *title));
        let widths = columns.iter().map(|(_, _, width)| *width);
        let lines =
            rows.map(|row| Row::new(columns.iter().map(|(column, _, _)| column.value(row))));
        let table = Table::new(lines, widths)
            .header(header.bold().bg(palette().panel))
            .highlight_symbol("› ")
            .row_highlight_style(Style::new().bg(palette().accent).fg(Color::Black));
        frame.render_stateful_widget(table, body, state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        collect::{SampleState, Snapshot},
        core::Owner,
        ui::FilterAction,
    };
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn combined_addresses_and_filter_hidden_remote_after_resize() {
        crate::i18n::select("en-US");
        let tcp = EndpointRow {
            protocol: Protocol::Tcp,
            local: "192.168.123.123:45678".parse().unwrap(),
            remote: Some("203.111.222.123:12345".parse().unwrap()),
            tcp_state: Some("ESTABLISHED"),
            owner: Some(Owner {
                pid: 1234567,
                name: Some("web app".into()),
            }),
        };
        let udp = EndpointRow {
            protocol: Protocol::Udp,
            local: "[::1]:53".parse().unwrap(),
            remote: None,
            tcp_state: None,
            owner: None,
        };
        let mut snapshot = Snapshot::default();
        snapshot.endpoints.state = SampleState::Ready;
        snapshot.endpoints.data = Some(vec![tcp, udp].into());
        let ctx = PageCtx {
            snapshot: &snapshot,
            readonly: true,
            message: None,
            confirm: None,
            termination: "",
        };
        let mut page = NetworkPage::default();
        let show = |page: &mut NetworkPage, width| {
            let mut term = Terminal::new(TestBackend::new(width, 10)).unwrap();
            term.draw(|frame| page.render(false, frame, &ctx)).unwrap();
            [1, 2, 3].map(|y| {
                (0..width)
                    .map(|x| term.backend().buffer()[(x, y)].symbol())
                    .collect::<String>()
            })
        };
        for width in [120, 80] {
            let [header, first, second] = show(&mut page, width);
            for (title, value) in [
                ("Proto", "TCP"),
                ("Local address", "192.168.123.123:45678"),
                ("Remote address", "203.111.222.123:12345"),
                ("TCP state", "ESTABLISHED"),
                ("PID", "1234567"),
                ("Process", "web app"),
            ] {
                let start = header.find(title).unwrap_or_else(|| panic!("{header}"));
                assert!(
                    first
                        .chars()
                        .skip(start)
                        .collect::<String>()
                        .starts_with(value),
                    "{header}\n{first}"
                );
            }
            assert!(second.contains("[::1]:53"));
            assert!(
                second
                    .chars()
                    .skip(header.find("Remote address").unwrap())
                    .take(15)
                    .all(|c| c == ' ')
            );
        }
        page.handle(PageAction::Down, &ctx);
        assert!(show(&mut page, 40)[2].contains('›'));
        for action in std::iter::once(FilterAction::Begin)
            .chain(":12345".chars().map(FilterAction::Input))
            .chain([FilterAction::Apply])
        {
            page.handle(PageAction::Filter(action), &ctx);
        }
        let [_, first, second] = show(&mut page, 40);
        assert!(
            first.contains("45678") && first.contains("1234567"),
            "{first}"
        );
        assert!(second.trim().is_empty());
    }
}
