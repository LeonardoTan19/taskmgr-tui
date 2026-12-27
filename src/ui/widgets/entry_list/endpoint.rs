use super::{Column, ListRow};
use crate::{
    common::clean_name,
    core::EndpointRow,
    i18n::tr,
    ui::{Tab, widgets::data_table::Order},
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
    let remote = width >= 60;
    let state = width >= 54;
    // Reserve space for the selection marker, gaps, PID and process name.
    let address_width = match width {
        0..=25 => width.saturating_sub(9),
        26..=53 => width.saturating_sub(23).max(7),
        54..=59 => width - 33,
        60..=95 => ((width - 37) / 2).min(23),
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
    if width < 26 {
        return columns;
    }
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

#[test]
fn responsive_columns_keep_ipv6_ports_visible() {
    for (width, count) in [
        (22, 2),
        (53, 4),
        (54, 5),
        (59, 5),
        (60, 6),
        (95, 6),
        (96, 6),
    ] {
        assert_eq!(columns(width).len(), count);
    }
    let addr = "[2001:db8:abcd:ffff::1]:65535".parse().unwrap();
    for width in [7, 12, 23] {
        let text = address(addr, Constraint::Length(width));
        assert_eq!(text.chars().count(), usize::from(width));
        assert!(text.ends_with("…:65535"));
    }
}
