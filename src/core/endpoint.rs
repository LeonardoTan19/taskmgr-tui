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
