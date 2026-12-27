use crate::{
    core::{CpuTopology, SourceError},
    sources::io_error,
};
use std::{
    mem::{offset_of, size_of},
    ptr,
};
use windows::{Win32::System::Registry::*, core::w};
use windows_sys::Win32::System::SystemInformation::*;

pub(crate) fn model() -> Result<String, SourceError> {
    let read = |key: windows::core::PCWSTR| {
        let mut value = [0u16; 256];
        let mut len = size_of_val(&value) as u32;
        // SAFETY: len is the writable capacity in bytes of value.
        unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                w!("HARDWARE\\DESCRIPTION\\System\\BIOS"),
                key,
                RRF_RT_REG_SZ,
                None,
                Some(value.as_mut_ptr().cast()),
                Some(&mut len),
            )
        }
        .ok()
        .map_err(super::win_error)?;
        Ok::<_, SourceError>(
            String::from_utf16_lossy(&value[..len as usize / 2])
                .trim_end_matches('\0')
                .trim()
                .to_owned(),
        )
    };
    Ok(format!(
        "{} {}",
        read(w!("SystemManufacturer")).unwrap_or_default(),
        read(w!("SystemProductName"))?
    ))
}

pub(crate) fn topology() -> Result<CpuTopology, SourceError> {
    let packages = groups(RelationProcessorPackage)?;
    let cores = groups(RelationProcessorCore)?;
    let mut sockets = CpuTopology::new();
    for core in cores {
        let socket = packages
            .iter()
            .position(|package| core.iter().all(|id| package.contains(id)))
            .ok_or(SourceError::Unavailable)?;
        sockets.entry(socket).or_default().push(core);
    }
    if sockets.len() != packages.len() {
        return Err(SourceError::Unavailable);
    }
    Ok(sockets)
}

fn groups(relation: LOGICAL_PROCESSOR_RELATIONSHIP) -> Result<Vec<Vec<usize>>, SourceError> {
    let mut size = 0;
    // SAFETY: the first call only queries the required buffer size.
    unsafe {
        GetLogicalProcessorInformationEx(relation, ptr::null_mut(), &mut size);
    }
    if size == 0 {
        return Err(io_error(std::io::Error::last_os_error()));
    }
    let mut storage = vec![0u64; (size as usize).div_ceil(8)];
    // SAFETY: storage is aligned and holds at least size bytes.
    if unsafe { GetLogicalProcessorInformationEx(relation, storage.as_mut_ptr().cast(), &mut size) }
        == 0
    {
        return Err(io_error(std::io::Error::last_os_error()));
    }
    // SAFETY: on success size is the number of bytes written into storage.
    parse(unsafe { std::slice::from_raw_parts(storage.as_ptr().cast(), size as usize) })
        .ok_or(SourceError::Unavailable)
}

// Records and GroupMask arrays are variable length, including on multi-group hosts.
fn parse(mut data: &[u8]) -> Option<Vec<Vec<usize>>> {
    let mut result = Vec::new();
    while !data.is_empty() {
        let size = u32::from_ne_bytes(data.get(4..8)?.try_into().ok()?) as usize;
        let (record, rest) = data.split_at_checked(size)?;
        data = rest;
        let processor =
            record.get(offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Anonymous)..)?;
        let at = offset_of!(PROCESSOR_RELATIONSHIP, GroupCount);
        let count = u16::from_ne_bytes(processor.get(at..at + 2)?.try_into().ok()?) as usize;
        let start = offset_of!(PROCESSOR_RELATIONSHIP, GroupMask);
        let stride = size_of::<GROUP_AFFINITY>();
        let mut ids = Vec::new();
        for affinity in processor
            .get(start..start + count * stride)?
            .chunks_exact(stride)
        {
            let at = offset_of!(GROUP_AFFINITY, Group);
            let mask = usize::from_ne_bytes(affinity[..at].try_into().ok()?);
            let group = u16::from_ne_bytes(affinity[at..at + 2].try_into().ok()?) as usize;
            for bit in 0..usize::BITS {
                if mask & (1 << bit) != 0 {
                    ids.push(group * 64 + bit as usize);
                }
            }
        }
        if ids.is_empty() {
            return None;
        }
        result.push(ids);
    }
    (!result.is_empty()).then_some(result)
}

#[test]
fn masks_keep_processor_groups_distinct() {
    let mut record = vec![0u8; 32 + 2 * size_of::<GROUP_AFFINITY>()];
    let size = record.len() as u32;
    record[4..8].copy_from_slice(&size.to_ne_bytes());
    record[30] = 2;
    record[32] = 3;
    record[32 + size_of::<GROUP_AFFINITY>()] = 2;
    record[32 + size_of::<GROUP_AFFINITY>() + size_of::<usize>()] = 1;
    assert_eq!(parse(&record).unwrap(), [vec![0, 1, 65]]);
    assert!(parse(&record[..record.len() - 1]).is_none());
    assert!(parse(&[0; 8]).is_none());
}
