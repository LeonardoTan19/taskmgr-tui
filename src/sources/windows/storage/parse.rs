use super::{Extent, Partition};
use crate::core::DiskTime;
use std::mem::offset_of;
use windows_sys::Win32::System::Ioctl::*;

pub(super) fn disk_time(data: &[u8]) -> Option<DiskTime> {
    let idle = bytes(data, offset_of!(DISK_PERFORMANCE, IdleTime))?;
    let query = bytes(data, offset_of!(DISK_PERFORMANCE, QueryTime))?;
    (query > 0).then_some(DiskTime::Idle { idle, query })
}

pub(super) fn disk_key(data: &[u8]) -> Option<String> {
    type Header = DRIVE_LAYOUT_INFORMATION_EX;
    let offset = offset_of!(Header, Anonymous);
    match number(data, offset_of!(Header, PartitionStyle))? as i32 {
        PARTITION_STYLE_GPT => Some(format!(
            "{:032x}",
            u128::from_le_bytes(field(data, offset)?)
        )),
        PARTITION_STYLE_MBR => Some(format!("{:08x}", number(data, offset)?)),
        _ => None,
    }
}

fn field<const N: usize>(data: &[u8], offset: usize) -> Option<[u8; N]> {
    data.get(offset..)?.get(..N)?.try_into().ok()
}

pub(super) fn number(data: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(field(data, offset)?))
}

pub(super) fn bytes(data: &[u8], offset: usize) -> Option<u64> {
    i64::from_le_bytes(field(data, offset)?).try_into().ok()
}

fn entries<T>(data: &[u8], offset: usize, count: u32) -> Option<std::slice::ChunksExact<'_, u8>> {
    let len = (count as usize).checked_mul(size_of::<T>())?;
    Some(data.get(offset..)?.get(..len)?.chunks_exact(size_of::<T>()))
}

pub(super) fn partitions(data: &[u8]) -> Option<Vec<Partition>> {
    type Header = DRIVE_LAYOUT_INFORMATION_EX;
    type Part = PARTITION_INFORMATION_EX;
    let count = number(data, offset_of!(Header, PartitionCount))?;
    let mut parts = Vec::new();
    for p in entries::<Part>(data, offset_of!(Header, PartitionEntry), count)? {
        let number = number(p, offset_of!(Part, PartitionNumber))?;
        // MBR layouts include empty slots and extended partition containers.
        let len = bytes(p, offset_of!(Part, PartitionLength))?;
        if len == 0 || number == 0 {
            continue;
        }
        if self::number(p, offset_of!(Part, PartitionStyle))? == PARTITION_STYLE_MBR as u32
            && matches!(
                p[offset_of!(Part, Anonymous)] as u32,
                PARTITION_EXTENDED | PARTITION_XINT13_EXTENDED
            )
        {
            continue;
        }
        parts.push(Partition {
            number,
            start: bytes(p, offset_of!(Part, StartingOffset))?,
            len,
        });
    }
    Some(parts)
}

pub(super) fn extents(data: &[u8]) -> Option<Vec<Extent>> {
    type Header = VOLUME_DISK_EXTENTS;
    let count = number(data, offset_of!(Header, NumberOfDiskExtents))?;
    entries::<DISK_EXTENT>(data, offset_of!(Header, Extents), count)?
        .map(|e| {
            let len = bytes(e, offset_of!(DISK_EXTENT, ExtentLength))?;
            if len == 0 {
                return None;
            }
            Some(Extent {
                disk: number(e, offset_of!(DISK_EXTENT, DiskNumber))?,
                start: bytes(e, offset_of!(DISK_EXTENT, StartingOffset))?,
                len,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_time_requires_valid_idle_and_query_fields() {
        let mut data = [0u8; size_of::<DISK_PERFORMANCE>()];
        let query = offset_of!(DISK_PERFORMANCE, QueryTime);
        let idle = offset_of!(DISK_PERFORMANCE, IdleTime);
        assert_eq!(disk_time(&data), None);
        data[query..query + 8].copy_from_slice(&123456789012345i64.to_le_bytes());
        data[idle..idle + 8].copy_from_slice(&7654321000i64.to_le_bytes());
        assert_eq!(
            disk_time(&data),
            Some(DiskTime::Idle {
                idle: 7654321000,
                query: 123456789012345
            })
        );
        assert_eq!(disk_time(&data[..query + 7]), None);
        data[idle..idle + 8].copy_from_slice(&(-1i64).to_le_bytes());
        assert_eq!(disk_time(&data), None);
    }

    #[test]
    fn extent_array_requires_all_entries_and_positive_lengths() {
        let start = offset_of!(VOLUME_DISK_EXTENTS, Extents);
        let mut data = vec![0; start + 2 * size_of::<DISK_EXTENT>()];
        data[..4].copy_from_slice(&2u32.to_le_bytes());
        for (i, e) in data[start..]
            .as_chunks_mut::<{ size_of::<DISK_EXTENT>() }>()
            .0
            .iter_mut()
            .enumerate()
        {
            e[0] = i as u8;
            e[offset_of!(DISK_EXTENT, ExtentLength)] = 20;
        }
        let result = extents(&data).unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(result[1].disk, 1);
        assert!(extents(&data[..data.len() - 1]).is_none());
        let offset = start + offset_of!(DISK_EXTENT, ExtentLength);
        for length in [0_i64, -1] {
            let mut invalid = data.clone();
            invalid[offset..offset + 8].copy_from_slice(&length.to_le_bytes());
            assert!(extents(&invalid).is_none(), "length {length}");
        }
        data[..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(extents(&data).is_none());
    }

    #[test]
    fn mbr_skips_containers_and_empty_slots() {
        type Part = PARTITION_INFORMATION_EX;
        let start = offset_of!(DRIVE_LAYOUT_INFORMATION_EX, PartitionEntry);
        let mut data = vec![0; start + 4 * size_of::<Part>()];
        data[offset_of!(DRIVE_LAYOUT_INFORMATION_EX, PartitionCount)] = 4;
        for (i, p) in data[start..]
            .as_chunks_mut::<{ size_of::<Part>() }>()
            .0
            .iter_mut()
            .take(2)
            .enumerate()
        {
            p[offset_of!(Part, PartitionNumber)] = i as u8 + 1;
            p[offset_of!(Part, PartitionLength)] = 50;
            p[offset_of!(Part, Anonymous)] = [PARTITION_EXTENDED, PARTITION_IFS][i] as u8;
        }
        let result = partitions(&data).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].number, 2);
        assert!(partitions(&data[..start]).is_none());
    }

    #[test]
    fn gpt_partition_type_is_not_an_mbr_container() {
        type Header = DRIVE_LAYOUT_INFORMATION_EX;
        type Part = PARTITION_INFORMATION_EX;
        let mut data = vec![0; size_of::<Header>()];
        data[offset_of!(Header, PartitionStyle)] = PARTITION_STYLE_GPT as u8;
        data[offset_of!(Header, PartitionCount)] = 1;
        let p = &mut data[offset_of!(Header, PartitionEntry)..];
        p[offset_of!(Part, PartitionStyle)] = PARTITION_STYLE_GPT as u8;
        p[offset_of!(Part, PartitionNumber)] = 1;
        p[offset_of!(Part, StartingOffset)] = 8;
        p[offset_of!(Part, PartitionLength)] = 50;
        p[offset_of!(Part, Anonymous)] = PARTITION_EXTENDED as u8;
        let parts = partitions(&data).unwrap();
        assert!(matches!(
            parts.as_slice(),
            [Partition {
                number: 1,
                start: 8,
                len: 50
            }]
        ));
    }

    #[test]
    fn disk_key_uses_the_full_mbr_signature_or_gpt_id() {
        type Header = DRIVE_LAYOUT_INFORMATION_EX;
        for (style, len) in [(PARTITION_STYLE_MBR, 4), (PARTITION_STYLE_GPT, 16)] {
            let mut data = vec![0; size_of::<Header>()];
            data[offset_of!(Header, PartitionStyle)] = style as u8;
            let key = disk_key(&data).unwrap();
            data[offset_of!(Header, Anonymous) + len - 1] = 1;
            assert_ne!(key, disk_key(&data).unwrap());
        }
    }
}
