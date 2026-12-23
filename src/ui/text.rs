use crate::{
    core::{Change, EntryStatus, ServiceState, SessionState, SourceError},
    i18n::tr,
};
impl std::fmt::Display for SourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unavailable => tr("source_errors.unavailable"),
            Self::Denied => tr("source_errors.denied"),
            Self::Unsupported => tr("source_errors.unsupported"),
            Self::Io => tr("source_errors.io"),
            Self::Timeout => tr("source_errors.timeout"),
            Self::Cancelled => tr("source_errors.cancelled"),
            Self::Changed => tr("source_errors.target_changed"),
        })
    }
}
impl Change {
    pub fn label(&self) -> String {
        match self {
            Self::Service { name, start } => {
                if *start {
                    msg!("commands.change.start_service", name = name)
                } else {
                    msg!("commands.change.stop_service", name = name)
                }
            }
            Self::Startup { id, enable, .. } => {
                if *enable {
                    msg!("commands.change.enable_startup", name = id)
                } else {
                    msg!("commands.change.disable_startup", name = id)
                }
            }
        }
    }
}
impl EntryStatus {
    pub fn label(&self) -> &str {
        match self {
            Self::Native(s) => s,
            Self::Startup(enabled) => tr(match enabled {
                Some(true) => "startup.state.enabled",
                Some(false) => "startup.state.disabled",
                None => "startup.state.unknown",
            }),
            Self::Session(state) => tr(match state {
                SessionState::Active => "sessions.state.active",
                SessionState::Disconnected => "sessions.state.disconnected",
                SessionState::Other => "sessions.state.other",
            }),
            Self::Service { state, .. } => tr(match state {
                ServiceState::Running => "services.state.running",
                ServiceState::Stopped => "services.state.stopped",
                ServiceState::Paused => "services.state.paused",
                ServiceState::Starting => "services.state.starting",
                ServiceState::Stopping => "services.state.stopping",
                ServiceState::Transition => "services.state.transition",
                ServiceState::Failed => "services.state.failed",
                ServiceState::Active => "services.state.active",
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
