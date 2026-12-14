use crate::{
    core::{Change, EntryStatus, SourceError},
    i18n::tr,
};
impl std::fmt::Display for SourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unavailable => tr("error.unavailable"),
            Self::Denied => tr("error.denied"),
            Self::Unsupported => tr("error.unsupported"),
            Self::Io => tr("error.io"),
            Self::Timeout => tr("error.timeout"),
            Self::Cancelled => tr("error.cancelled"),
            Self::Changed => tr("error.changed"),
        })
    }
}
impl Change {
    pub fn label(&self) -> String {
        match self {
            Self::Service { name, start } => {
                format!(
                    "{} {}",
                    tr(if *start {
                        "change.start"
                    } else {
                        "change.stop"
                    }),
                    name
                )
            }
            Self::Startup { id, enable, .. } => {
                format!(
                    "{} {}",
                    tr(if *enable {
                        "change.enable"
                    } else {
                        "change.disable"
                    }),
                    id
                )
            }
        }
    }
}
impl EntryStatus {
    pub fn label(&self) -> &str {
        match self {
            Self::Native(s) => s,
            Self::Enabled => tr("status.enabled"),
            Self::Disabled => tr("status.disabled"),
            #[cfg(windows)]
            Self::Unknown => tr("status.unknown"),
            #[cfg(windows)]
            Self::Active => tr("status.active"),
            #[cfg(windows)]
            Self::Disconnected => tr("status.disconnected"),
            #[cfg(windows)]
            Self::Other => tr("status.other"),
            #[cfg(windows)]
            Self::Running => tr("status.running"),
            #[cfg(windows)]
            Self::Stopped => tr("status.stopped"),
            #[cfg(windows)]
            Self::Paused => tr("status.paused"),
            #[cfg(windows)]
            Self::Starting => tr("status.starting"),
            #[cfg(windows)]
            Self::Stopping => tr("status.stopping"),
            #[cfg(windows)]
            Self::Transition => tr("status.transition"),
        }
    }
}
