use super::Inspector;
use crate::{
    common::{bytes, local_time},
    i18n::tr,
    ui::widgets::sparkline::sparkline,
};

impl Inspector {
    pub(super) fn overview(&self) -> Vec<(&'static str, Option<String>)> {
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

    pub(super) fn performance(&self, width: usize) -> Vec<(&'static str, Option<String>)> {
        let disk_error = self
            .row
            .metrics
            .as_ref()
            .and_then(|m| m.profile.as_ref()?.disk_error);
        let partial_tcp = matches!(self.traffic.back(), Some((_, Some(sample))) if sample.partial);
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
                        .map(|(_, p)| p.map(|sample| sample.bps[i - 4]))
                        .collect()
                };
                let mut latest = match (i, samples.last().copied().flatten()) {
                    (0, Some(v)) => format!("{:.2}%", v as f64 / 100.),
                    (1, Some(v)) => bytes(v),
                    (2 | 3, None) => disk_error.map_or_else(|| "—".into(), |e| e.to_string()),
                    (_, value) => crate::ui::text::rate(value),
                };
                if i >= 4 && partial_tcp {
                    latest.insert(0, '~');
                }
                let plot = sparkline(&samples);
                (label, Some(format!("{latest}  {plot}")))
            })
            .collect()
    }
}
