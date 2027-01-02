use super::{Change, SourceError};
use crate::query::field::{Accessor, Field, Searchable};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartupInfo {
    pub source: &'static str,
    pub scope: &'static str,
    pub state: String,
    pub command: String,
    pub context: String,
    pub reason: Option<&'static str>,
}

impl StartupInfo {
    pub fn state(enabled: Option<bool>) -> String {
        match enabled {
            Some(true) => "enabled",
            Some(false) => "disabled",
            None => "unknown",
        }
        .into()
    }
}

impl Entry {
    pub fn startup_info(&self) -> Option<&StartupInfo> {
        match &self.status {
            EntryStatus::Startup(info) => Some(info),
            _ => None,
        }
    }

    pub fn missing(source: String, error: SourceError) -> Self {
        Self {
            name: source,
            status: EntryStatus::Missing(error),
            detail: String::new(),
            change: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub status: EntryStatus,
    pub detail: String,
    pub change: Option<Change>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntryStatus {
    Native(String),
    Startup(Box<StartupInfo>),
    Missing(SourceError),
    Service {
        state: ServiceState,
        native: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceState {
    Running,
    Stopped,
    #[allow(dead_code, reason = "Only pausable services report this state")]
    Paused,
    Starting,
    Stopping,
    Transition,
    #[allow(
        dead_code,
        reason = "Some sources only distinguish running and stopped"
    )]
    Failed,
    #[allow(
        dead_code,
        reason = "An active service need not have a running process"
    )]
    Active,
}

impl EntryStatus {
    pub fn native_service(&self) -> Option<&str> {
        match self {
            Self::Service { native, .. } => native.as_deref(),
            _ => None,
        }
    }
}

impl From<&str> for EntryStatus {
    fn from(value: &str) -> Self {
        Self::Native(value.to_owned())
    }
}

impl EntryStatus {
    /// Locale-independent names for scripts and exported queries.
    pub fn code(&self) -> &str {
        match self {
            Self::Native(text) => text,
            Self::Missing(_) => "missing",
            Self::Startup(info) => &info.state,
            Self::Service { state, .. } => match state {
                ServiceState::Running => "running",
                ServiceState::Stopped => "stopped",
                ServiceState::Paused => "paused",
                ServiceState::Starting => "starting",
                ServiceState::Stopping => "stopping",
                ServiceState::Transition => "transition",
                ServiceState::Failed => "failed",
                ServiceState::Active => "active",
            },
        }
    }
}

impl Entry {
    pub const STATUS: &'static str = "status";

    const NAME_FIELD: Field<Self> =
        Field::new("name", Accessor::Text(|r| Some(r.name.as_str().into())));
    const STATUS_FIELD: Field<Self> = Field::<Self>::new(
        Self::STATUS,
        Accessor::Text(|r| Some(r.status.code().into())),
    )
    .also(Accessor::Text(|r| {
        r.status.native_service().map(Into::into)
    }))
    .aliases(&["state"]);
    const DETAIL_FIELD: Field<Self> =
        Field::new("detail", Accessor::Text(|r| Some(r.detail.as_str().into())));
    pub const SERVICE_FIELDS: &'static [Field<Self>] = &[
        Self::NAME_FIELD,
        Self::STATUS_FIELD.candidates(&[
            "running",
            "stopped",
            "paused",
            "starting",
            "stopping",
            "failed",
            "active",
            "transition",
        ]),
        Self::DETAIL_FIELD,
    ];
}

impl Searchable for Entry {
    const FIELDS: &'static [Field<Self>] = &[
        Self::NAME_FIELD,
        Self::STATUS_FIELD.candidates(&["enabled", "disabled", "static", "generated", "unknown"]),
        Field::<Self>::new(
            "source",
            Accessor::Text(|r| Some(r.startup_info()?.source.into())),
        )
        .candidates(&["xdg", "systemd", "StartupTask"]),
        Field::<Self>::new(
            "scope",
            Accessor::Text(|r| Some(r.startup_info()?.scope.into())),
        )
        .candidates(&["user", "system", "machine"]),
        Self::DETAIL_FIELD,
        Field::<Self>::new(
            "command",
            Accessor::Text(|r| Some(r.startup_info()?.command.as_str().into())),
        )
        .aliases(&["cmd"]),
        Field::<Self>::new(
            "context",
            Accessor::Text(|r| Some(r.startup_info()?.context.as_str().into())),
        ),
    ];
}
