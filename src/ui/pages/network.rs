use crate::ui::widgets::entry_list::{EntryList, ListRow};
use crate::{
    config::keys::Focus,
    ui::{Page, PageAction, PageCtx, PageIntent},
};
#[derive(Default)]
pub(super) struct NetworkPage {
    pub(super) list: EntryList<EndpointRow>,
}

impl Page for NetworkPage {
    fn input(&self) -> crate::ui::PageInput<'_> {
        self.list.input(Focus::Network, false)
    }
    fn mouse(&mut self, event: crossterm::event::MouseEvent) -> bool {
        self.list.mouse(event)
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
        let action = self.list.selected(&ctx.snapshot.endpoints).map(|_| {
            (
                crate::config::keys::Binding::ShowOwner,
                tr("actions.detail"),
            )
        });
        self.list.draw(
            frame,
            ctx,
            &ctx.snapshot.endpoints,
            (),
            action.as_slice(),
            None,
        );
    }
}

use crate::{
    common::clean_name,
    core::EndpointRow,
    i18n::tr,
    ui::{
        Tab,
        widgets::{data_table::Order, entry_list::Column},
    },
};
use ratatui::layout::Constraint;
use std::net::SocketAddr;

fn address(addr: SocketAddr, constraint: Constraint) -> String {
    let text = addr.to_string();
    let Constraint::Length(width) = constraint else {
        return text;
    };
    let width = usize::from(width);
    if text.len() <= width {
        return text;
    }
    // SocketAddr is ASCII. Keep the port visible even for long IPv6 addresses.
    let suffix = format!(":{}", addr.port());
    let prefix = width.saturating_sub(suffix.len() + 1);
    format!("{}…{suffix}", &text[..prefix])
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EndpointKey {
    Protocol,
    Local,
    Peer,
    State,
    Pid,
    Process,
}

fn columns(width: u16) -> Vec<Column<EndpointRow>> {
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
    columns.push(Column::<EndpointRow>::new(
        EndpointKey::Protocol,
        tr("network.columns.protocol"),
        Length(5),
        |row, _| row.protocol_label().into(),
    ));
    columns.push(Column::new(
        EndpointKey::Local,
        tr("network.columns.local"),
        Length(address_width),
        |row, width| address(row.local, width).into(),
    ));
    if remote {
        columns.push(Column::new(
            EndpointKey::Peer,
            tr("network.columns.peer"),
            Length(address_width),
            |row, width| {
                row.remote
                    .map(|addr| address(addr, width).into())
                    .unwrap_or_default()
            },
        ));
    }
    if state {
        columns.push(Column::new(
            EndpointKey::State,
            tr("network.columns.tcp_state"),
            Length(if full { 14 } else { 11 }),
            |row, _| row.tcp_state.unwrap_or_default().into(),
        ));
    }
    columns.push(Column::new(
        EndpointKey::Pid,
        "PID",
        Length(if full { 10 } else { 7 }),
        |row, _| row.pid().into(),
    ));
    columns.push(Column::new(
        EndpointKey::Process,
        tr("network.columns.process"),
        Fill(1),
        |row, _| clean_name(row.process_name()),
    ));
    columns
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
    fn summary(&self) -> String {
        self.search_summary()
    }
    type Key = EndpointKey;
    fn columns(_: (), width: u16) -> Vec<Column<Self>> {
        columns(width)
    }
    fn compare(a: &Self, b: &Self, order: Order<EndpointKey>) -> std::cmp::Ordering {
        use EndpointKey::*;

        match order.key {
            Protocol => order.compare(Some(a.protocol_label()), Some(b.protocol_label())),
            Local => order.compare(Some(a.local), Some(b.local)),
            Peer => order.compare(a.remote, b.remote),
            State => order.compare(a.tcp_state, b.tcp_state),
            Pid => order.compare(
                a.owner.as_ref().map(|o| o.pid),
                b.owner.as_ref().map(|o| o.pid),
            ),
            Process => order.compare(
                a.owner.as_ref().and_then(|o| o.name.as_deref()),
                b.owner.as_ref().and_then(|o| o.name.as_deref()),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        collect::{SampleState, Snapshot},
        core::{Owner, Protocol},
        ui::FilterAction,
    };
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn pid_sort_tracks_the_field_across_resize_and_refresh() {
        use crate::ui::pages::tests::mouse;
        use crossterm::event::{MouseButton::Left, MouseEventKind::Down};
        crate::i18n::select("en-US");
        let row = |pid: Option<u32>| EndpointRow {
            protocol: Protocol::Tcp,
            local: "127.0.0.1:80".parse().unwrap(),
            remote: None,
            tcp_state: None,
            owner: pid.map(|pid| Owner {
                pid,
                name: Some(format!("app{pid}")),
            }),
        };
        let mut snapshot = Snapshot::default();
        snapshot.endpoints.state = SampleState::Ready;
        snapshot.endpoints.data = Some(vec![row(Some(10)), row(None), row(Some(2))].into());
        let mut page = NetworkPage::default();
        let render = |page: &mut NetworkPage, snapshot: &Snapshot, width: u16| {
            let mut term = Terminal::new(TestBackend::new(width, 12)).unwrap();
            let ctx = PageCtx {
                snapshot,
                readonly: true,
                confirm: None,
                message: None,
                termination: "",
                recording: None,
            };
            term.draw(|f| page.render(false, f, &ctx)).unwrap();
            [1, 2, 3, 4].map(|y| {
                (0..width)
                    .map(|x| term.backend().buffer()[(x, y)].symbol())
                    .collect::<String>()
            })
        };
        let header = render(&mut page, &snapshot, 120);
        assert!(page.mouse(mouse(Down(Left), header[0].find("PID").unwrap() as u16, 1)));
        let [title, first, second, unknown] = render(&mut page, &snapshot, 50);
        assert!(title.contains("PID↑"));
        assert!(first.contains("app2") && second.contains("app10") && second.starts_with('›'));
        assert!(unknown.contains('?'));
        snapshot.endpoints.data = Some(vec![row(None), row(Some(10)), row(Some(2))].into());
        let [title, first, second, _] = render(&mut page, &snapshot, 120);
        assert!(first.contains("app2") && second.starts_with('›'));
        assert!(page.mouse(mouse(Down(Left), title.find("PID").unwrap() as u16, 1)));
        let [title, first, _, unknown] = render(&mut page, &snapshot, 120);
        assert!(title.contains("PID↓") && first.contains("app10") && unknown.contains('?'));
    }

    #[test]
    fn responsive_columns_keep_the_port_visible() {
        for (width, count) in [(53, 4), (54, 5), (71, 5), (72, 6), (95, 6), (96, 6)] {
            assert_eq!(columns(width).len(), count);
        }
        let addr = "[2001:db8:abcd:ffff::1]:65535".parse().unwrap();
        for width in [7, 12, 23] {
            let text = address(addr, Constraint::Length(width));
            assert_eq!(text.chars().count(), usize::from(width));
            assert!(text.ends_with("…:65535"));
        }
    }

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
            recording: None,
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
