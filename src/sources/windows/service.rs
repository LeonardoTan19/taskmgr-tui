use super::win_error;
use crate::sources::{Change, Entries, Entry, SourceError, remaining_ms};
use std::time::{Duration, Instant};
use windows::{
    Win32::{Foundation::ERROR_MORE_DATA, System::Services::*},
    core::{HSTRING, Owned},
};

pub fn services() -> Entries {
    let mut rows = Vec::new();
    let mut resume = 0;
    // Supply an aligned 256 KiB page. SCM stores both records and strings here.
    let mut page = vec![0usize; 262144 / size_of::<usize>()];
    unsafe {
        let manager = Owned::new(
            OpenSCManagerW(None, None, SC_MANAGER_ENUMERATE_SERVICE).map_err(win_error)?,
        );
        loop {
            let (mut needed, mut count) = (0, 0);
            let bytes = std::slice::from_raw_parts_mut(page.as_mut_ptr().cast::<u8>(), 262144);
            let result = EnumServicesStatusExW(
                *manager,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_STATE_ALL,
                Some(bytes),
                &mut needed,
                &mut count,
                Some(&mut resume),
                None,
            );
            if let Err(error) = &result
                && (error.code() != ERROR_MORE_DATA.to_hresult() || count == 0)
            {
                return Err(win_error(error.clone()));
            }
            for item in std::slice::from_raw_parts(
                page.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(),
                count as usize,
            ) {
                let name = item
                    .lpServiceName
                    .to_string()
                    .map_err(|_| SourceError::Io)?;
                let state = item.ServiceStatusProcess.dwCurrentState;
                let status = match state {
                    SERVICE_RUNNING => crate::core::ServiceState::Running,
                    SERVICE_STOPPED => crate::core::ServiceState::Stopped,
                    SERVICE_PAUSED => crate::core::ServiceState::Paused,
                    SERVICE_START_PENDING => crate::core::ServiceState::Starting,
                    SERVICE_STOP_PENDING => crate::core::ServiceState::Stopping,
                    _ => crate::core::ServiceState::Transition,
                };
                let change =
                    matches!(state, SERVICE_RUNNING | SERVICE_STOPPED).then(|| Change::Service {
                        name: name.clone(),
                        start: state == SERVICE_STOPPED,
                    });
                rows.push(Entry {
                    name,
                    status: crate::core::EntryStatus::Service {
                        state: status,
                        native: None,
                    },
                    detail: item.lpDisplayName.to_string().unwrap_or_default(),
                    change,
                });
            }
            if result.is_ok() {
                break;
            }
        }
    }
    rows.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(rows)
}
pub(in crate::sources) fn set(
    name: &str,
    start: bool,
    deadline: Instant,
) -> Result<(), SourceError> {
    unsafe {
        let manager =
            Owned::new(OpenSCManagerW(None, None, SC_MANAGER_CONNECT).map_err(win_error)?);
        let rights = SERVICE_QUERY_STATUS | if start { SERVICE_START } else { SERVICE_STOP };
        let handle =
            Owned::new(OpenServiceW(*manager, &HSTRING::from(name), rights).map_err(win_error)?);
        let mut status = SERVICE_STATUS::default();
        QueryServiceStatus(*handle, &mut status).map_err(win_error)?;
        let (before, after) = if start {
            (SERVICE_STOPPED, SERVICE_RUNNING)
        } else {
            (SERVICE_RUNNING, SERVICE_STOPPED)
        };
        if status.dwCurrentState != before {
            return Err(SourceError::Changed);
        }
        remaining_ms(deadline)?;
        if start {
            StartServiceW(*handle, None)
        } else {
            ControlService(*handle, SERVICE_CONTROL_STOP, &mut status)
        }
        .map_err(win_error)?;
        loop {
            remaining_ms(deadline)?;
            QueryServiceStatus(*handle, &mut status).map_err(win_error)?;
            if status.dwCurrentState == after {
                return Ok(());
            }
            if start && status.dwCurrentState == SERVICE_STOPPED {
                return Err(SourceError::Io);
            }
            std::thread::sleep(Duration::from_millis(80));
        }
    }
}
