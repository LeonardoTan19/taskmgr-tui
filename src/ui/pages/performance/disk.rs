use super::*;
use crate::common::clean_name;
use crate::ui::theme::palette;
pub(super) fn metric(
    d: &DomainView<Vec<crate::core::DiskInfo>, crate::collect::history::Rates>,
    item: Option<&Item>,
    window: Window,
) -> Metric {
    let id = match item {
        Some(Item::Device(id)) => Some(id.as_str()),
        _ => None,
    };

    let Some(rows) = d.data.as_ref().filter(|r| !r.is_empty()) else {
        return empty(tr("perf.disk"), d);
    };
    let selected = rows.iter().find(|v| Some(v.id.as_str()) == id);
    let read = |r: &[crate::core::DiskInfo]| {
        peak(
            r.iter()
                .filter(|v| id.is_none_or(|i| v.id == i))
                .map(|v| v.read_bps),
        )
    };
    let write = |r: &[crate::core::DiskInfo]| {
        peak(
            r.iter()
                .filter(|v| id.is_none_or(|i| v.id == i))
                .map(|v| v.write_bps),
        )
    };
    let name = if let Some(v) = selected.or_else(|| (rows.len() == 1).then(|| &rows[0])) {
        msg!(
            "perf.capacity",
            device = clean_name(&v.name),
            used = bytes(v.total.saturating_sub(v.available)),
            total = bytes(v.total),
            free = bytes(v.available)
        )
    } else {
        msg!("perf.disks", count = rows.len())
    };
    Metric {
        detail: msg!(
            "perf.io",
            name = name,
            read = rate(read(rows)),
            write = rate(write(rows))
        ),
        status: health(d),
        series: vec![
            series(window, d, tr("perf.read"), palette().accent, |r| {
                peak(r.selected(id).map(|pair| pair[0])).map(|v| v as f64)
            }),
            series(window, d, tr("perf.write"), palette().secondary, |r| {
                peak(r.selected(id).map(|pair| pair[1])).map(|v| v as f64)
            }),
        ],
        unit: Unit::Rate,
    }
}
