use super::win_error;
use crate::sources::{Entries, Entry};
use windows::{Win32::System::RemoteDesktop::*, core::PWSTR};

struct Buffer(*mut std::ffi::c_void);
impl Drop for Buffer {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { WTSFreeMemory(self.0) }
        }
    }
}
pub fn sessions() -> Entries {
    let mut rows = Vec::new();
    unsafe {
        let mut info = std::ptr::null_mut();
        let mut count = 0;
        WTSEnumerateSessionsW(None, 0, 1, &mut info, &mut count).map_err(win_error)?;
        let _list = Buffer(info.cast());
        for index in 0..count {
            let session = &*info.add(index as usize);
            if session.State == WTSListen || session.SessionId == 0 {
                continue;
            }
            let mut user = PWSTR::null();
            let mut size = 0;
            WTSQuerySessionInformationW(None, session.SessionId, WTSUserName, &mut user, &mut size)
                .map_err(win_error)?;
            let _user = Buffer(user.0.cast());
            if size <= 2 || user.is_null() {
                continue;
            }
            let name = user.to_string().unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            let state = if session.State == WTSActive {
                crate::core::SessionState::Active
            } else if session.State == WTSDisconnected {
                crate::core::SessionState::Disconnected
            } else {
                crate::core::SessionState::Other
            };
            rows.push(Entry {
                name,
                status: crate::core::EntryStatus::Session(state),
                detail: format!(
                    "ID {}  {}",
                    session.SessionId,
                    if session.pWinStationName.is_null() {
                        String::new()
                    } else {
                        session.pWinStationName.to_string().unwrap_or_default()
                    }
                ),
                change: None,
            });
        }
    }
    Ok(rows)
}
