use super::*;
use crate::common::clean_name;
use crate::core::{DiskInfo, DiskKind};
use crate::ui::theme::palette;

pub(super) fn summary(v: &DiskInfo) -> String {
    let device = clean_name(&v.name);
    let mut text = if v.layout.kind == DiskKind::Volume {
        let device = format!("{device}  {}", clean_name(&v.layout.filesystem));
        msg!(
            "performance.disk.capacity",
            device = device.trim_end(),
            used = bytes(v.used_bytes()),
            total = bytes(v.total),
            free = bytes(v.available)
        )
    } else {
        let kind = tr(match v.layout.kind {
            DiskKind::Partition => "performance.disk.partition",
            DiskKind::Virtual => "performance.disk.virtual",
            _ => "performance.disk.device",
        });
        let mut text = format!("{kind} · {device}\n{}", bytes(v.total));
        if let Some(free) = v.layout.unallocated {
            text.push_str(&msg!("performance.disk.unallocated", size = bytes(free)));
        }
        text
    };
    if !v.layout.backing.is_empty() {
        text.push_str(&format!(
            "\n{} {}",
            tr("performance.disk.backing"),
            clean_name(&v.layout.backing.join(", "))
        ));
    }
    text
}

pub(super) fn metric(
    d: &DomainView<Vec<DiskInfo>, crate::collect::history::Rates>,
    item: Option<&Item>,
    window: Window,
) -> Metric {
    if matches!(item, Some(Item::Auxiliary)) {
        return Metric {
            detail: tr("performance.disk.auxiliary_hint").into(),
            status: health(d),
            readings: Default::default(),
            series: vec![],
            unit: Unit::Rate,
        };
    }
    let id = item.and_then(Item::device_id);
    let Some(rows) = d.data.as_ref().filter(|r| !r.is_empty()) else {
        return empty(Category::Disk.title(), d);
    };
    let selected = rows.iter().find(|v| Some(v.id.as_str()) == id);
    let aggregate = if id.is_none() {
        DiskInfo::device_total(rows)
    } else {
        None
    };
    let (name, [read, write]) = if let Some(v) = selected {
        (summary(v), [v.read_bps, v.write_bps])
    } else if let Some((count, total)) = aggregate {
        (msg!("performance.disk.total", count = count), total)
    } else {
        let name = if rows.len() == 1 {
            summary(&rows[0])
        } else {
            msg!("performance.disk.peaks", count = rows.len())
        };
        (
            name,
            [
                peak(rows.iter().map(|v| v.read_bps)),
                peak(rows.iter().map(|v| v.write_bps)),
            ],
        )
    };
    let history = |r: &crate::collect::history::Rates, i: usize| {
        // Never join historical mount peaks to a device-total curve after hotplug.
        match (id, aggregate, r.total) {
            (None, Some(_), Some(total)) => total[i],
            (None, Some(_), None) | (None, None, Some(_)) => None,
            _ => peak(r.selected(id).map(|pair| pair[i])),
        }
        .map(|v| v as f64)
    };
    let (read, write) = (rate(read), rate(write));
    Metric {
        detail: msg!(
            "performance.disk.io",
            name = name,
            read = read,
            write = write
        ),
        readings: [read, write],
        status: health(d),
        series: vec![
            series(
                window,
                d,
                tr("performance.disk.read"),
                Category::Disk.color(),
                |r| history(r, 0),
            ),
            series(
                window,
                d,
                tr("performance.disk.write"),
                palette().secondary,
                |r| history(r, 1),
            ),
        ],
        unit: Unit::Rate,
    }
}
