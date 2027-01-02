use crate::{
    core::{Change, EntryStatus, ServiceState, SourceError},
    i18n::tr,
};

use ratatui::{
    style::Style,
    text::{Line, Span},
};

/// Keep a styled prefix on the first line and wrap the value at grapheme boundaries.
pub(super) fn wrap_field(
    lines: &mut Vec<Line<'static>>,
    mut line: Line<'static>,
    value: &str,
    width: usize,
) {
    let mut used = line.width();
    let mut part = String::new();
    for g in Span::raw(value).styled_graphemes(Style::default()) {
        let w = Span::raw(g.symbol).width();
        if used > 0 && used + w > width {
            line.push_span(std::mem::take(&mut part));
            lines.push(line);
            line = Line::default();
            used = 0;
        }
        part.push_str(g.symbol);
        used += w;
    }
    line.push_span(part);
    lines.push(line);
}

#[test]
fn wrapped_fields_preserve_prefix_and_graphemes() {
    let mut lines = Vec::new();
    wrap_field(&mut lines, Line::raw("ID "), "中e\u{301}文", 5);
    wrap_field(&mut lines, Line::default(), "中文", 1);
    wrap_field(&mut lines, Line::raw("ID "), "", 5);
    assert_eq!(
        lines.iter().map(ToString::to_string).collect::<Vec<_>>(),
        ["ID 中", "e\u{301}文", "中", "文", "ID "]
    );
}

pub(super) fn network_label(net: &crate::core::NetworkInfo) -> String {
    use crate::core::Duplex;
    let name = crate::common::clean_name(&net.name);
    let Some(link) = net.link else {
        return name.into_owned();
    };
    let speed = |bps: u64| {
        let (scale, unit) = if bps >= 1_000_000_000 {
            (1_000_000_000, "Gbps")
        } else {
            (1_000_000, "Mbps")
        };
        let value = format!("{:.3}", bps as f64 / scale as f64);
        format!(
            "{} {unit}",
            value.trim_end_matches('0').trim_end_matches('.')
        )
    };
    let rates = if link.rx == link.tx {
        speed(link.rx)
    } else {
        format!("↓ {} ↑ {}", speed(link.rx), speed(link.tx))
    };
    let duplex = match link.duplex {
        Some(Duplex::Full) => tr("performance.network.duplex_full"),
        Some(Duplex::Half) => tr("performance.network.duplex_half"),
        None => tr("performance.network.duplex_unknown"),
    };
    format!("{name} · {rates} · {duplex}")
}

pub(super) fn rate(v: Option<u64>) -> String {
    v.map(|v| format!("{}/s", crate::common::bytes(v)))
        .unwrap_or_else(|| "—".into())
}

pub(super) fn pct(v: Option<f32>) -> String {
    v.filter(|x| x.is_finite())
        .map(|v| format!("{v:.1}%"))
        .unwrap_or_else(|| "—".into())
}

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
            Self::Missing(_) => tr("startup.state.missing"),
            Self::Startup(info) => match info.state.as_str() {
                "enabled" => tr("startup.state.enabled"),
                "disabled" => tr("startup.state.disabled"),
                "unknown" => tr("startup.state.unknown"),
                "static" => tr("startup.state.static"),
                "generated" => tr("startup.state.generated"),
                "masked" => tr("startup.state.masked"),
                "masked-runtime" => tr("startup.state.masked_runtime"),
                "enabled-runtime" => tr("startup.state.enabled_runtime"),
                "linked" => tr("startup.state.linked"),
                "linked-runtime" => tr("startup.state.linked_runtime"),
                "indirect" => tr("startup.state.indirect"),
                "transient" => tr("startup.state.transient"),
                "alias" => tr("startup.state.alias"),
                "bad" => tr("startup.state.bad"),
                other => other,
            },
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
        for (locale, running) in [("en-US", "Running"), ("zh-CN", "运行中")] {
            crate::i18n::select(locale);
            assert_eq!(
                EntryStatus::Service {
                    state: ServiceState::Running,
                    native: Some("active/running".into())
                }
                .label(),
                running
            );
            assert_eq!(native.label(), "active/running");
        }
        crate::i18n::select(original);
    }
}
