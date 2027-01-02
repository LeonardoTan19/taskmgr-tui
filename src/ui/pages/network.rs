use crate::{
    config::keys::{Binding, Focus},
    core::EndpointRow,
    i18n::tr,
    ui::{Page, PageAction, PageCtx, PageIntent, widgets::entry_list::EntryList},
};

#[derive(Default)]
pub(super) struct NetworkPage {
    pub(super) list: EntryList<EndpointRow>,
}

impl NetworkPage {
    pub(super) fn set_hide_unknown_connections(&mut self, hide: bool) {
        self.list.set_row_filter(if hide {
            Some(|row| row.owner.is_some())
        } else {
            None
        });
    }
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

        if action == PageAction::Toggle {
            self.set_hide_unknown_connections(!self.list.has_row_filter());
            self.list.update(view);
        } else {
            self.list.handle(action, view);
        }
        None
    }
    fn draw(&mut self, frame: &mut ratatui::Frame<'_>, ctx: &PageCtx<'_>) {
        let mut actions = Vec::with_capacity(2);
        if self.list.selected(&ctx.snapshot.endpoints).is_some() {
            actions.push((Binding::ShowOwner, Binding::ShowOwner.description()));
        }
        actions.push((
            Binding::ToggleUnknownConnections,
            tr(if self.list.has_row_filter() {
                "network.show_unknown_connections"
            } else {
                "network.hide_unknown_connections"
            }),
        ));
        self.list
            .draw(frame, ctx, &ctx.snapshot.endpoints, (), &actions, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing::test_terminal;
    use crate::{
        collect::{SampleState, Snapshot},
        core::{Owner, Protocol},
        ui::testing::filter_actions,
    };

    #[test]
    fn hide_unknown_connections_combines_with_search_and_refresh() {
        let row = |protocol, pid: Option<u32>| EndpointRow {
            protocol,
            local: "127.0.0.1:80".parse().unwrap(),
            remote: None,
            tcp_state: None,
            owner: pid.map(|pid| Owner { pid, name: None }),
        };
        let mut snapshot = Snapshot::default();
        snapshot.endpoints.data = Some(
            vec![
                row(Protocol::Tcp, None),
                row(Protocol::Udp, None),
                row(Protocol::Tcp, Some(1)),
                row(Protocol::Udp, Some(2)),
            ]
            .into(),
        );
        let mut page = NetworkPage::default();
        let ctx = PageCtx::read_only(&snapshot);
        page.on_snapshot(&ctx);
        assert_eq!(page.list.position(), (1, 4));
        page.handle(PageAction::Toggle, &ctx);
        assert_eq!(page.list.position(), (1, 2));
        assert_eq!(page.list.selected(&snapshot.endpoints).unwrap().pid(), "1");
        for action in filter_actions("protocol:udp") {
            page.handle(action, &ctx);
        }
        assert_eq!(page.list.position(), (1, 1));
        assert_eq!(page.list.selected(&snapshot.endpoints).unwrap().pid(), "2");

        snapshot.endpoints.data =
            Some(vec![row(Protocol::Udp, None), row(Protocol::Tcp, Some(1))].into());
        let ctx = PageCtx::read_only(&snapshot);
        page.on_snapshot(&ctx);
        assert_eq!(page.list.position(), (0, 0));
        page.handle(PageAction::Toggle, &ctx);
        assert_eq!(page.list.position(), (1, 1));
        assert_eq!(page.list.filter.text(), "protocol:udp");
    }

    #[test]
    fn pid_sort_tracks_the_field_across_resize_and_refresh() {
        use crate::ui::testing::mouse;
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
            let mut term = test_terminal(width, 12);
            let ctx = PageCtx::read_only(snapshot);
            page.on_snapshot(&ctx);
            term.draw(|f| page.draw(f, &ctx)).unwrap();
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
        assert!(first.contains("app2") && second.contains("app10") && second.starts_with('▎'));
        assert!(unknown.contains('?'));
        snapshot.endpoints.data = Some(vec![row(None), row(Some(10)), row(Some(2))].into());
        let [title, first, second, _] = render(&mut page, &snapshot, 120);
        assert!(first.contains("app2") && second.starts_with('▎'));
        assert!(page.mouse(mouse(Down(Left), title.find("PID").unwrap() as u16, 1)));
        let [title, first, _, unknown] = render(&mut page, &snapshot, 120);
        assert!(title.contains("PID↓") && first.contains("app10") && unknown.contains('?'));
    }

    #[test]
    fn combined_addresses_filter_and_responsive_columns() {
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
        let ctx = PageCtx::read_only(&snapshot);
        let mut page = NetworkPage::default();
        let show = |page: &mut NetworkPage, width| {
            let mut term = test_terminal(width, 10);
            page.on_snapshot(&ctx);
            term.draw(|frame| page.draw(frame, &ctx)).unwrap();
            [1, 2, 3].map(|y| {
                (0..width)
                    .map(|x| term.backend().buffer()[(x, y)].symbol())
                    .collect::<String>()
            })
        };
        for width in [120, 80] {
            let [header, first, second] = show(&mut page, width);
            let column = |title: &str| {
                let (prefix, _) = header
                    .split_once(title)
                    .unwrap_or_else(|| panic!("{header}"));
                ratatui::text::Line::from(prefix).width()
            };
            for (title, value) in [
                ("Proto", "TCP"),
                ("Local address", "192.168.123.123:45678"),
                ("Remote address", "203.111.222.123:12345"),
                ("TCP state", "ESTABLISHED"),
                ("PID", "1234567"),
                ("Process", "web app"),
            ] {
                let start = column(title);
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
                    .skip(column("Remote address"))
                    .take(15)
                    .all(|c| c == ' ')
            );
        }
        page.handle(PageAction::Down, &ctx);
        assert!(show(&mut page, 40)[2].starts_with('▎'));
        for action in filter_actions(":12345") {
            page.handle(action, &ctx);
        }
        let [_, first, second] = show(&mut page, 40);
        assert!(
            first.contains("45678") && first.contains("1234567"),
            "{first}"
        );
        assert!(second.trim().is_empty());
    }
}
