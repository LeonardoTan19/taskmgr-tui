//! One-shot socket queries. Sampling enumerates sockets and may block.
pub use crate::core::{Endpoint, Owner, Protocol};
pub use crate::sources::endpoints::sample;
use std::net::IpAddr;

#[derive(Default)]
pub struct EndpointFilter<'a> {
    pub port: Option<u16>,
    pub address: Option<IpAddr>,
    pub pid: Option<u32>,
    pub name: Option<&'a str>,
    pub tcp_state: Option<&'a str>,
}

impl EndpointFilter<'_> {
    /// Address and port must match the same side, PID and name the same owner.
    pub fn matches(&self, row: &Endpoint) -> bool {
        std::iter::once(row.local).chain(row.remote).any(|side| {
            self.port.is_none_or(|port| port == side.port())
                && self.address.is_none_or(|ip| ip == side.ip())
        }) && self
            .tcp_state
            .is_none_or(|state| row.tcp_state.is_some_and(|s| s.eq_ignore_ascii_case(state)))
            && ((self.pid.is_none() && self.name.is_none())
                || row.owners.iter().any(|owner| {
                    self.pid.is_none_or(|pid| owner.pid == pid)
                        && self.name.is_none_or(|name| {
                            owner
                                .name
                                .as_ref()
                                .is_some_and(|s| s.to_lowercase().contains(&name.to_lowercase()))
                        })
                }))
    }
}
