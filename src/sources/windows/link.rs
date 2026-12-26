use crate::core::LinkSpeed;
use windows_sys::Win32::NetworkManagement::{
    IpHelper::{IF_TYPE_SOFTWARE_LOOPBACK, IF_TYPE_TUNNEL, MIB_IF_ROW2},
    Ndis::{IfOperStatusUp, MediaConnectStateDisconnected},
};

#[cfg(windows)]
pub(super) fn read(alias: &str) -> Option<LinkSpeed> {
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
    speed(&row)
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
    Some(LinkSpeed::Directional {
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
        Some(LinkSpeed::Directional {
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
