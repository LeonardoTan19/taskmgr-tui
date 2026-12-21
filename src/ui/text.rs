use crate::{
    core::{Change, EntryStatus, ServiceState, SessionState, SourceError},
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
            Self::Startup(enabled) => tr(match enabled {
                Some(true) => "status.enabled",
                Some(false) => "status.disabled",
                None => "status.unknown",
            }),
            Self::Session(state) => tr(match state {
                SessionState::Active => "status.active",
                SessionState::Disconnected => "status.disconnected",
                SessionState::Other => "status.other",
            }),
            Self::Service { state, .. } => tr(match state {
                ServiceState::Running => "status.running",
                ServiceState::Stopped => "status.stopped",
                ServiceState::Paused => "status.paused",
                ServiceState::Starting => "status.starting",
                ServiceState::Stopping => "status.stopping",
                ServiceState::Transition => "status.transition",
                ServiceState::Failed => "status.service_failed",
                ServiceState::Active => "status.active",
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_statuses_follow_the_locale_but_native_text_is_verbatim() {
        let original = crate::i18n::locale();
        let native = EntryStatus::Native("active/running".into());
        for (locale, running, active) in
            [("en-US", "Running", "Active"), ("zh-CN", "运行中", "活动")]
        {
            crate::i18n::select(locale);
            assert_eq!(
                EntryStatus::Service {
                    state: ServiceState::Running,
                    native: Some("active/running".into())
                }
                .label(),
                running
            );
            assert_eq!(EntryStatus::Session(SessionState::Active).label(), active);
            assert_eq!(native.label(), "active/running");
        }
        crate::i18n::select(original);
    }
}
