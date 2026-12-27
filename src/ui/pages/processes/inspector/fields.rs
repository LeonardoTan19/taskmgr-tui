use super::{Inspector, Section};
use crate::{
    common::{bytes, local_time},
    i18n::tr,
    ui::widgets::sparkline::sparkline,
};

impl Inspector {
    pub(super) fn section_fields(&self, width: usize) -> Vec<(&'static str, Option<String>)> {
        match self.section {
            Section::Overview => self.overview(),
            Section::Performance => self.performance(width.saturating_sub(24).max(4)),
            Section::Connections => self
                .connections
                .iter()
                .flat_map(|rows| rows.iter())
                .map(|r| {
                    (
                        r.protocol_label(),
                        Some(format!(
                            "{}  {}  {}",
                            r.local,
                            r.remote.map(|a| a.to_string()).unwrap_or_default(),
                            r.tcp_state.unwrap_or_default()
                        )),
                    )
                })
                .collect(),
        }
    }

    fn overview(&self) -> Vec<(&'static str, Option<String>)> {
        let r = &self.row;
        let metrics = r.metrics.as_deref();
        let profile = metrics.and_then(|m| m.profile.as_deref());
        vec![
            (tr("table.columns.name"), Some(r.name.clone())),
            ("PID", Some(r.key.pid.to_string())),
            (tr("inspector.parent"), r.parent.map(|p| p.to_string())),
            (
                tr("table.columns.user"),
                r.user.as_deref().map(str::to_owned),
            ),
            (
                tr("table.columns.status"),
                profile.map(|p| p.status.clone()),
            ),
            (
                tr("inspector.started"),
                (r.key.start_time != 0)
                    .then(|| local_time(r.key.start_time))
                    .flatten(),
            ),
            (tr("inspector.exe"), profile.and_then(|p| p.exe.clone())),
            (tr("inspector.cwd"), profile.and_then(|p| p.cwd.clone())),
            (
                tr("inspector.command"),
                profile
                    .filter(|_| self.revealed)
                    .and_then(|p| p.command.clone()),
            ),
        ]
    }

    fn performance(&self, width: usize) -> Vec<(&'static str, Option<String>)> {
        let labels = [
            "CPU",
            tr("table.columns.memory"),
            tr("performance.disk.read"),
            tr("performance.disk.write"),
            tr("inspector.tcp_receive"),
            tr("inspector.tcp_send"),
        ];
        labels
            .into_iter()
            .enumerate()
            .map(|(i, label)| {
                let samples: Vec<_> = if i < 4 {
                    self.history
                        .iter()
                        .skip(self.history.len().saturating_sub(width))
                        .map(|(_, p)| p[i])
                        .collect()
                } else {
                    self.traffic
                        .iter()
                        .skip(self.traffic.len().saturating_sub(width))
                        .map(|(_, p)| p.map(|pair| pair[i - 4]))
                        .collect()
                };
                let latest = samples.last().copied().flatten().map_or_else(
                    || "—".to_owned(),
                    |v| match i {
                        0 => format!("{:.2}%", v as f64 / 100.),
                        1 => bytes(v),
                        _ => crate::ui::text::rate(Some(v)),
                    },
                );
                let plot = sparkline(&samples);
                (label, Some(format!("{latest}  {plot}")))
            })
            .collect()
    }
}
