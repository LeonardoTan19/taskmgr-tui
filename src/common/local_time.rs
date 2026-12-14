//! Render Unix timestamps in the system's local time zone.

/// Formats a Unix timestamp as `YYYY-MM-DD HH:MM:SS` in the system time zone.
///
/// The offset is resolved for the given instant, so daylight-saving
/// transitions are reflected. Returns `None` when the platform cannot
/// represent the value.
pub fn local_time(seconds: u64) -> Option<String> {
    let (year, month, day, hour, minute, second) = parts(seconds)?;
    Some(format!(
        "{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}"
    ))
}

#[cfg(target_os = "linux")]
fn parts(seconds: u64) -> Option<(i32, i32, i32, i32, i32, i32)> {
    let seconds = libc::time_t::try_from(seconds).ok()?;
    // SAFETY: `localtime_r` is thread safe, writes only to the provided
    // buffer, and signals failure with a null return value.
    let mut tm = unsafe { std::mem::zeroed::<libc::tm>() };
    if unsafe { libc::localtime_r(&seconds, &mut tm) }.is_null() {
        return None;
    }
    Some((
        tm.tm_year.checked_add(1900)?,
        tm.tm_mon.checked_add(1)?,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec,
    ))
}

#[cfg(windows)]
fn parts(seconds: u64) -> Option<(i32, i32, i32, i32, i32, i32)> {
    use std::ptr;
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::Time::SystemTimeToTzSpecificLocalTime;

    let instant = time::OffsetDateTime::from_unix_timestamp(i64::try_from(seconds).ok()?).ok()?;
    let utc = SYSTEMTIME {
        wYear: u16::try_from(instant.year()).ok()?,
        wMonth: u16::from(u8::from(instant.month())),
        wDayOfWeek: u16::from(instant.weekday().number_days_from_sunday()),
        wDay: u16::from(instant.day()),
        wHour: u16::from(instant.hour()),
        wMinute: u16::from(instant.minute()),
        wSecond: u16::from(instant.second()),
        wMilliseconds: instant.millisecond(),
    };
    let mut local = SYSTEMTIME::default();
    // SAFETY: a null time-zone pointer selects the currently active time zone;
    // both SYSTEMTIME pointers stay valid for the duration of the call.
    if unsafe { SystemTimeToTzSpecificLocalTime(ptr::null(), &utc, &mut local) } == 0 {
        return None;
    }
    Some((
        i32::from(local.wYear),
        i32::from(local.wMonth),
        i32::from(local.wDay),
        i32::from(local.wHour),
        i32::from(local.wMinute),
        i32::from(local.wSecond),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_a_readable_date_and_time() {
        let text = local_time(1_789_999_900).expect("valid timestamp");
        assert_eq!(text.len(), 19, "{text}");
        assert!(text.starts_with("2026-"), "{text}");
        for (index, expected) in [(4, '-'), (7, '-'), (10, ' '), (13, ':'), (16, ':')] {
            assert_eq!(text.chars().nth(index), Some(expected), "{text}");
        }
        assert!(
            text.chars()
                .enumerate()
                .all(|(index, ch)| matches!(index, 4 | 7 | 10 | 13 | 16) || ch.is_ascii_digit()),
            "{text}"
        );
    }

    #[test]
    fn rejects_values_beyond_the_platform_time_range() {
        assert!(local_time(u64::MAX).is_none());
    }
}
