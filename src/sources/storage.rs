use crate::core::{DiskCounters, DiskLayout};

pub(super) fn volume(
    d: &sysinfo::Disk,
    layout: DiskLayout,
    io: Option<(u64, u64)>,
) -> DiskCounters {
    DiskCounters {
        layout: DiskLayout {
            filesystem: d.file_system().to_string_lossy().into_owned(),
            ..layout
        },
        id: format!("{:?}:{:?}", d.id(), d.mount_point()),
        name: format!(
            "{}  {}",
            d.mount_point().display(),
            d.name().to_string_lossy()
        ),
        total: d.total_space(),
        available: d.available_space(),
        read_bytes: io.map(|v| v.0),
        write_bytes: io.map(|v| v.1),
        time: None,
    }
}

// Partition gaps include alignment and partition-table metadata. A raw disk
// may itself hold a filesystem, so do not report it as entirely unallocated.
pub(super) fn gaps(size: u64, mut parts: Vec<(Option<u64>, u64)>) -> Option<u64> {
    if parts.is_empty() {
        return None;
    }
    parts.sort_unstable();
    let mut end = 0;
    let mut free = 0;
    for (start, len) in parts {
        let start = start?;
        free += start.checked_sub(end)?;
        end = start.checked_add(len)?;
        if end > size {
            return None;
        }
    }
    Some(free + (size - end))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partition_gaps_reject_missing_overlapping_and_out_of_bounds_extents() {
        assert_eq!(gaps(100, vec![(Some(60), 25), (Some(5), 50)]), Some(25));
        assert_eq!(gaps(100, vec![]), None);
        assert_eq!(gaps(100, vec![(None, 10)]), None);
        assert_eq!(gaps(100, vec![(Some(5), 50), (Some(30), 20)]), None);
        assert_eq!(gaps(100, vec![(Some(75), 40)]), None);
        assert_eq!(gaps(u64::MAX, vec![(Some(u64::MAX), 1)]), None);
    }
}
