use crate::sources::{Entries, Entry, io_error};
use std::io::Read;

fn field(bytes: &[libc::c_char]) -> String {
    let bytes: Vec<_> = bytes
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}
fn parse(mut input: impl Read) -> Entries {
    let mut rows = Vec::new();
    // utmp is an array of native records. A private reader avoids the global
    // getutxent cursor and lets us distinguish EOF from a truncated record.
    let mut bytes = [0u8; size_of::<libc::utmpx>()];
    while input.read(&mut bytes[..1]).map_err(io_error)? != 0 {
        input.read_exact(&mut bytes[1..]).map_err(io_error)?;
        // Linux utmpx consists of integer fields and fixed-length arrays.
        // The entire record was read above; the byte buffer may be unaligned.
        let row = unsafe { bytes.as_ptr().cast::<libc::utmpx>().read_unaligned() };
        if row.ut_type == libc::USER_PROCESS {
            rows.push(Entry {
                name: field(&row.ut_user),
                status: crate::core::EntryStatus::Native(field(&row.ut_line)),
                detail: format!("PID {}  {}", row.ut_pid, field(&row.ut_host)),
                change: None,
            });
        }
    }
    Ok(rows)
}
pub fn sessions() -> Entries {
    let file = std::fs::File::open("/var/run/utmp").map_err(io_error)?;
    parse(std::io::BufReader::new(file))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_login_records_and_no_partial_reads() {
        let mut records = vec![0; 2 * size_of::<libc::utmpx>()];
        let offset = std::mem::offset_of!(libc::utmpx, ut_type);
        records[offset..offset + 2].copy_from_slice(&libc::USER_PROCESS.to_ne_bytes());
        let name = std::mem::offset_of!(libc::utmpx, ut_user);
        records[name..name + 5].copy_from_slice(b"demo\0");
        let rows = parse(&records[..]).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "demo");
        assert!(rows[0].change.is_none());
        assert!(matches!(
            parse(&records[..records.len() - 1]),
            Err(crate::core::SourceError::Io)
        ));
    }
}
