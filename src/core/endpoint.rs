use crate::query::field::{Accessor, Field, Searchable};
use std::net::SocketAddr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Tcp,
    Udp,
}

/// Observed ownership only. A PID alone cannot identify a process instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner {
    pub pid: u32,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub protocol: Protocol,
    pub local: SocketAddr,
    pub remote: Option<SocketAddr>,
    pub tcp_state: Option<&'static str>,
    /// Best effort. Empty means no visible owner.
    pub owners: Vec<Owner>,
}

/// One visible owner per row, including sockets with no known owner.
#[derive(Debug, Clone)]
pub struct EndpointRow {
    pub protocol: Protocol,
    pub local: SocketAddr,
    pub remote: Option<SocketAddr>,
    pub tcp_state: Option<&'static str>,
    pub owner: Option<Owner>,
}

impl Endpoint {
    /// Keep owner predicates correlated, and retain sockets with unknown owners.
    pub fn into_rows(self) -> impl Iterator<Item = EndpointRow> {
        let unknown = self.owners.is_empty().then_some(None);
        self.owners
            .into_iter()
            .map(Some)
            .chain(unknown)
            .map(move |owner| EndpointRow {
                protocol: self.protocol,
                local: self.local,
                remote: self.remote,
                tcp_state: self.tcp_state,
                owner,
            })
    }
}

impl EndpointRow {
    pub(crate) fn protocol_label(&self) -> &'static str {
        match self.protocol {
            Protocol::Tcp => "TCP",
            Protocol::Udp => "UDP",
        }
    }
    pub(crate) fn process_name(&self) -> &str {
        self.owner
            .as_ref()
            .and_then(|o| o.name.as_deref())
            .unwrap_or("?")
    }
    pub(crate) fn pid(&self) -> String {
        self.owner
            .as_ref()
            .map_or_else(|| "?".into(), |o| o.pid.to_string())
    }
    pub(crate) fn search_summary(&self) -> String {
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
}
impl Searchable for EndpointRow {
    const FIELDS: &'static [Field<Self>] = &[
        Field::<Self>::new(
            "protocol",
            Accessor::Text(|r| Some(r.protocol_label().into())),
        )
        .aliases(&["proto"])
        .candidates(&["TCP", "UDP"]),
        Field::<Self>::new(
            "local",
            Accessor::Text(|r| Some(r.local.to_string().into())),
        ),
        Field::<Self>::new(
            "remote",
            Accessor::Text(|r| r.remote.map(|a| a.to_string().into())),
        ),
        Field::<Self>::new("state", Accessor::Text(|r| r.tcp_state.map(Into::into)))
            .aliases(&["status"])
            .candidates(&[
                "LISTEN",
                "ESTABLISHED",
                "TIME_WAIT",
                "CLOSE_WAIT",
                "SYN_SENT",
                "SYN_RECV",
                "FIN_WAIT1",
                "FIN_WAIT2",
                "CLOSE",
                "LAST_ACK",
                "CLOSING",
            ]),
        Field::<Self>::new("pid", Accessor::Identifier(|r| Some(r.owner.as_ref()?.pid))),
        Field::<Self>::new(
            "name",
            Accessor::Text(|r| r.owner.as_ref()?.name.as_deref().map(Into::into)),
        )
        .aliases(&["process"]),
    ];

    const NAMED_ONLY: &'static [Field<Self>] = &[
        Field::<Self>::new(
            "port",
            Accessor::Identifier(|r| Some(r.local.port().into())),
        )
        .also(Accessor::Identifier(|r| r.remote.map(|a| a.port().into())))
        .candidates(&["443", "80", "22", "53"]),
        Field::<Self>::new(
            "ip",
            Accessor::Text(|r| Some(r.local.ip().to_string().into())),
        )
        .also(Accessor::Text(|r| {
            r.remote.map(|a| a.ip().to_string().into())
        })),
    ];

    fn extra_text(&self, needle: &str) -> Option<std::borrow::Cow<'_, str>> {
        (needle.contains(' ') || needle.contains('?')).then(|| self.search_summary().into())
    }
}
