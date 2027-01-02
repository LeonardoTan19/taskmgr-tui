use crate::core::LinkSpeed;
use windows_sys::Win32::NetworkManagement::{
    IpHelper::{IF_TYPE_SOFTWARE_LOOPBACK, IF_TYPE_TUNNEL, MIB_IF_ROW2},
    Ndis::{
        IfOperStatusUp, MediaConnectStateDisconnected, MediaDuplexStateFull, MediaDuplexStateHalf,
        NDIS_LINK_STATE,
    },
};

#[cfg(windows)]
#[derive(Default)]
pub(super) struct Links {
    entries: std::collections::HashMap<windows::core::GUID, LinkSpeed>,
    refreshed: Option<std::time::Instant>,
}

#[cfg(windows)]
impl Links {
    pub(super) fn update(&mut self, rows: &mut [crate::core::NetworkCounters]) {
        if self
            .refreshed
            .is_none_or(|when| when.elapsed() >= std::time::Duration::from_secs(5))
        {
            self.entries.clear();
            self.refreshed = Some(std::time::Instant::now());
        }
        let mut next = std::collections::HashMap::new();
        for net in &mut *rows {
            let Some(row) = read(&net.name) else { continue };
            let g = row.InterfaceGuid;
            let guid = windows::core::GUID::from_values(g.data1, g.data2, g.data3, g.data4);
            if guid == windows::core::GUID::zeroed() {
                continue;
            }
            net.id = format!("{guid:?}");
            let Some(mut link) = speed(&row) else {
                continue;
            };
            // Keep the live rates, refreshing the slower driver query on changes.
            link.duplex = match self.entries.get(&guid) {
                Some(old) if (old.rx, old.tx) == (link.rx, link.tx) => old.duplex,
                _ => duplex(guid),
            };
            next.insert(guid, link);
            net.link = Some(link);
        }
        self.entries = next;
        rows.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    }
}

#[cfg(windows)]
fn duplex(guid: windows::core::GUID) -> Option<crate::core::Duplex> {
    use std::{
        fs::OpenOptions,
        os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    };
    use windows_sys::Win32::{
        NetworkManagement::Ndis::OID_GEN_LINK_STATE, System::IO::DeviceIoControl,
    };
    // ntddndis.h: CTL_CODE(FILE_DEVICE_PHYSICAL_NETCARD, 0, METHOD_OUT_DIRECT, FILE_ANY_ACCESS).
    const IOCTL_NDIS_QUERY_GLOBAL_STATS: u32 = 0x170002;
    let file = OpenOptions::new()
        .access_mode(0)
        .open(format!(r"\\.\{{{guid:?}}}"))
        .ok()?;
    let oid = OID_GEN_LINK_STATE;
    let mut state = NDIS_LINK_STATE::default();
    let mut written = 0;
    // SAFETY: synchronous query with a live adapter handle and initialized, correctly sized buffers.
    let ok = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            IOCTL_NDIS_QUERY_GLOBAL_STATS,
            (&raw const oid).cast(),
            size_of_val(&oid) as u32,
            (&raw mut state).cast(),
            size_of_val(&state) as u32,
            &mut written,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return None;
    }
    decode_duplex(&state, written)
}

fn decode_duplex(state: &NDIS_LINK_STATE, written: u32) -> Option<crate::core::Duplex> {
    if written as usize != size_of_val(state)
        || usize::from(state.Header.Size) != size_of_val(state)
        || state.MediaConnectState == MediaConnectStateDisconnected
    {
        return None;
    }
    if state.MediaDuplexState == MediaDuplexStateFull {
        Some(crate::core::Duplex::Full)
    } else if state.MediaDuplexState == MediaDuplexStateHalf {
        Some(crate::core::Duplex::Half)
    } else {
        None
    }
}

#[cfg(windows)]
fn read(alias: &str) -> Option<MIB_IF_ROW2> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        ConvertInterfaceAliasToLuid, GetIfEntry2Ex, MibIfEntryNormalWithoutStatistics,
    };
    let alias: Vec<_> = alias.encode_utf16().chain([0]).collect();
    let mut row = MIB_IF_ROW2::default();
    // SAFETY: the alias is NUL-terminated and row stays writable through both calls.
    // Keep sysinfo's existing octet counters and query only interface metadata.
    unsafe {
        if ConvertInterfaceAliasToLuid(alias.as_ptr(), &mut row.InterfaceLuid) != 0
            || GetIfEntry2Ex(MibIfEntryNormalWithoutStatistics, &mut row) != 0
        {
            return None;
        }
    }
    Some(row)
}

fn speed(row: &MIB_IF_ROW2) -> Option<LinkSpeed> {
    // HardwareInterface is the first bit of InterfaceAndOperStatusFlags.
    if row.InterfaceAndOperStatusFlags._bitfield & 1 == 0
        || row.OperStatus != IfOperStatusUp
        || row.MediaConnectState == MediaConnectStateDisconnected
        || matches!(row.Type, IF_TYPE_SOFTWARE_LOOPBACK | IF_TYPE_TUNNEL)
        || matches!(row.ReceiveLinkSpeed, 0 | u64::MAX)
        || matches!(row.TransmitLinkSpeed, 0 | u64::MAX)
    {
        return None;
    }
    Some(LinkSpeed {
        duplex: None,
        rx: row.ReceiveLinkSpeed,
        tx: row.TransmitLinkSpeed,
    })
}

#[test]
fn only_online_hardware_with_known_directional_speeds_contributes() {
    use windows_sys::Win32::NetworkManagement::IpHelper::{MIB_IF_ROW2_0, MIB_IF_TYPE_ETHERNET};
    let row = MIB_IF_ROW2 {
        InterfaceAndOperStatusFlags: MIB_IF_ROW2_0 { _bitfield: 1 },
        Type: MIB_IF_TYPE_ETHERNET,
        OperStatus: IfOperStatusUp,
        ReceiveLinkSpeed: 866_700_000,
        TransmitLinkSpeed: 433_300_000,
        ..Default::default()
    };
    assert_eq!(
        speed(&row),
        Some(LinkSpeed {
            duplex: None,
            rx: 866_700_000,
            tx: 433_300_000
        })
    );
    for invalid in [
        MIB_IF_ROW2 {
            InterfaceAndOperStatusFlags: Default::default(),
            ..row
        },
        MIB_IF_ROW2 {
            OperStatus: 2,
            ..row
        },
        MIB_IF_ROW2 {
            Type: IF_TYPE_TUNNEL,
            ..row
        },
        MIB_IF_ROW2 {
            ReceiveLinkSpeed: 0,
            ..row
        },
        MIB_IF_ROW2 {
            TransmitLinkSpeed: u64::MAX,
            ..row
        },
        MIB_IF_ROW2 {
            MediaConnectState: MediaConnectStateDisconnected,
            ..row
        },
    ] {
        assert_eq!(speed(&invalid), None);
    }
}

#[test]
fn duplex_requires_a_complete_and_known_driver_reply() {
    use crate::core::Duplex;
    let mut state = NDIS_LINK_STATE::default();
    let size = size_of_val(&state) as u32;
    state.Header.Size = size as u16;
    assert_eq!(decode_duplex(&state, size), None);
    state.MediaDuplexState = MediaDuplexStateFull;
    assert_eq!(decode_duplex(&state, size), Some(Duplex::Full));
    state.MediaDuplexState = MediaDuplexStateHalf;
    assert_eq!(decode_duplex(&state, size), Some(Duplex::Half));
    assert_eq!(decode_duplex(&state, size - 1), None);
    state.Header.Size = 0;
    assert_eq!(decode_duplex(&state, size), None);
}
