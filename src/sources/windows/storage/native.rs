use super::parse::{bytes, disk_key, extents, number, partitions};
use super::*;
use std::{
    fs::{File, OpenOptions},
    mem::offset_of,
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_MORE_DATA, GetLastError},
    Storage::FileSystem::{
        BusTypeFileBackedVirtual, BusTypeSpaces, BusTypeVirtual, FILE_SHARE_READ, FILE_SHARE_WRITE,
        GetVolumeNameForVolumeMountPointW, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, QueryDosDeviceW,
    },
    System::{IO::DeviceIoControl, Ioctl::*},
};

fn open(path: &str) -> Option<File> {
    OpenOptions::new()
        .access_mode(0)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(path)
        .ok()
}

// Only synchronous metadata queries. Never interpret the variable-length output
// as a Rust struct: drivers can return short buffers or invalid array counts.
fn query(file: &File, code: u32) -> Option<Vec<u8>> {
    // StorageDeviceProperty and PropertyStandardQuery both have value zero.
    let property = [0u8; size_of::<STORAGE_PROPERTY_QUERY>()];
    let (input, len) = if code == IOCTL_STORAGE_QUERY_PROPERTY {
        (property.as_ptr().cast(), property.len() as u32)
    } else {
        (null(), 0)
    };
    let mut buf = vec![0u8; 512];
    loop {
        let mut n = 0;
        // SAFETY: file and buffers live through the synchronous call, with
        // lengths bounded by their allocations. No overlapped operation.
        if unsafe {
            DeviceIoControl(
                file.as_raw_handle(),
                code,
                input,
                len,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut n,
                std::ptr::null_mut(),
            )
        } != 0
        {
            buf.truncate(n as usize);
            return Some(buf);
        }
        if buf.len() >= 1024 * 1024
            || !matches!(
                unsafe { GetLastError() },
                ERROR_MORE_DATA | ERROR_INSUFFICIENT_BUFFER
            )
        {
            return None;
        }
        buf.resize(buf.len() * 2, 0);
    }
}

fn volume(path: &Path) -> Option<File> {
    let mut mount: Vec<_> = path.as_os_str().encode_wide().collect();
    if mount.last() != Some(&u16::from(b'\\')) {
        mount.push(u16::from(b'\\'));
    }
    mount.push(0);
    let mut guid = [0u16; 64];
    // SAFETY: mount is terminated and guid has room for the advertised length.
    if unsafe {
        GetVolumeNameForVolumeMountPointW(mount.as_ptr(), guid.as_mut_ptr(), guid.len() as u32)
    } == 0
    {
        return None;
    }
    let end = guid.iter().position(|c| *c == 0)?;
    open(String::from_utf16(&guid[..end]).ok()?.strip_suffix('\\')?)
}

fn disks() -> Vec<u32> {
    let mut names = vec![0u16; 4096];
    loop {
        // SAFETY: a null name requests a list of DOS devices in this buffer.
        let len = unsafe { QueryDosDeviceW(null(), names.as_mut_ptr(), names.len() as u32) };
        if len != 0 {
            return names[..len as usize]
                .split(|c| *c == 0)
                .filter_map(|s| {
                    String::from_utf16(s)
                        .ok()?
                        .strip_prefix("PhysicalDrive")?
                        .parse()
                        .ok()
                })
                .collect();
        }
        if names.len() >= 1024 * 1024 || unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER {
            return vec![];
        }
        names.resize(names.len() * 2, 0);
    }
}

fn drive(index: u32, previous: Option<Drive>) -> Option<Drive> {
    let file = open(&format!(r"\\.\PhysicalDrive{index}"))?;
    // Drive indices are reusable. Only carry metadata across samples
    // with a matching, nonzero device GUID from the same open handle.
    let guid = query(&file, IOCTL_STORAGE_GET_DEVICE_NUMBER_EX).and_then(|data| {
        let offset = offset_of!(STORAGE_DEVICE_NUMBER_EX, DeviceGuid);
        let id = u128::from_le_bytes(data.get(offset..offset + 16)?.try_into().ok()?);
        (id != 0).then_some(id)
    });
    let mut drive = match previous {
        Some(d)
            if d.identity.is_some_and(|(id, when)| {
                Some(id) == guid && when.elapsed() < std::time::Duration::from_secs(10)
            }) =>
        {
            d
        }
        _ => metadata(&file, index, guid)?,
    };
    let io = query(&file, IOCTL_DISK_PERFORMANCE).unwrap_or_default();
    drive.row.time = parse::disk_time(&io);
    drive.row.read_bytes = bytes(&io, offset_of!(DISK_PERFORMANCE, BytesRead));
    drive.row.write_bytes = bytes(&io, offset_of!(DISK_PERFORMANCE, BytesWritten));
    Some(drive)
}

fn metadata(file: &File, index: u32, guid: Option<u128>) -> Option<Drive> {
    let geometry = query(file, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX)?;
    let total = bytes(&geometry, offset_of!(DISK_GEOMETRY_EX, DiskSize))?;
    if total == 0 {
        return None;
    }
    let info = query(file, IOCTL_STORAGE_QUERY_PROPERTY).unwrap_or_default();
    let model = number(
        &info,
        offset_of!(STORAGE_DEVICE_DESCRIPTOR, ProductIdOffset),
    )
    .filter(|n| *n > 0)
    .and_then(|offset| info.get(offset as usize..))
    .and_then(|s| s.split(|c| *c == 0).next())
    .and_then(|s| std::str::from_utf8(s).ok())
    .unwrap_or("")
    .trim();
    let bus =
        number(&info, offset_of!(STORAGE_DEVICE_DESCRIPTOR, BusType)).unwrap_or_default() as i32;
    let kind = if [BusTypeVirtual, BusTypeFileBackedVirtual, BusTypeSpaces].contains(&bus) {
        DiskKind::Virtual
    } else {
        DiskKind::Device
    };
    let layout = query(file, IOCTL_DISK_GET_DRIVE_LAYOUT_EX).unwrap_or_default();
    Some(Drive {
        identity: guid.map(|id| (id, std::time::Instant::now())),
        row: DiskCounters {
            id: guid.map_or_else(
                || {
                    format!(
                        "physical:{index}:{total}:{}",
                        disk_key(&layout).as_deref().unwrap_or(model)
                    )
                },
                |id| format!("physical:{id:032x}"),
            ),
            name: format!("PhysicalDrive{index} {model}").trim_end().into(),
            total,
            layout: DiskLayout {
                kind,
                ..Default::default()
            },
            ..Default::default()
        },
        parts: partitions(&layout).unwrap_or_default(),
    })
}

impl Layout {
    pub fn refresh(&mut self) {
        let mut previous = std::mem::take(&mut self.0);
        self.0 = disks()
            .into_iter()
            .filter_map(|n| Some((n, drive(n, previous.remove(&n))?)))
            .collect();
    }

    pub fn mount(&mut self, path: &Path) -> (Option<String>, Vec<String>) {
        let ranges = volume(path)
            .and_then(|f| query(&f, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS))
            .and_then(|data| extents(&data))
            .unwrap_or_default();
        for e in &ranges {
            if let std::collections::btree_map::Entry::Vacant(slot) = self.0.entry(e.disk)
                && let Some(d) = drive(e.disk, None)
            {
                slot.insert(d);
            }
        }
        self.links(&ranges)
    }
}
