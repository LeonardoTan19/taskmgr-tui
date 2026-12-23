use super::*;
use crate::common::clean_name;
use crate::core::{DiskInfo, DiskKind};
use crate::ui::theme::palette;

fn summary(v: &DiskInfo) -> String {
    let device = clean_name(&v.name);
    let mut text = if v.layout.kind == DiskKind::Volume {
        let device = format!("{device}  {}", clean_name(&v.layout.filesystem));
        msg!(
            "perf.capacity",
            device = device.trim_end(),
            used = bytes(v.total.saturating_sub(v.available)),
            total = bytes(v.total),
            free = bytes(v.available)
        )
    } else {
        let kind = tr(match v.layout.kind {
            DiskKind::Partition => "perf.partition",
            DiskKind::Virtual => "perf.virtual",
            _ => "perf.device",
        });
        let mut text = format!("{kind} · {device}\n{}", bytes(v.total));
        if let Some(free) = v.layout.unallocated {
            text.push_str(&msg!("perf.unallocated", size = bytes(free)));
        }
        text
    };
    if !v.layout.backing.is_empty() {
        text.push_str(&format!(
            "\n{} {}",
            tr("perf.backing"),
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
    let id = match item {
        Some(Item::Device(id)) => Some(id.as_str()),
        _ => None,
    };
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
        (msg!("perf.disk_total", count = count), total)
    } else {
        let name = if rows.len() == 1 {
            summary(&rows[0])
        } else {
            msg!("perf.disks", count = rows.len())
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
    Metric {
        detail: msg!(
            "perf.io",
            name = name,
            read = rate(read),
            write = rate(write)
        ),
        status: health(d),
        series: vec![
            series(window, d, tr("perf.read"), palette().accent, |r| {
                history(r, 0)
            }),
            series(window, d, tr("perf.write"), palette().secondary, |r| {
                history(r, 1)
            }),
        ],
        unit: Unit::Rate,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spanned_volume_shows_filesystem_and_backing_disks() {
        let volume = DiskInfo {
            name: "D:\\".into(),
            layout: crate::core::DiskLayout {
                filesystem: "NTFS".into(),
                backing: vec!["PhysicalDrive0".into(), "PhysicalDrive2".into()],
                ..Default::default()
            },
            ..Default::default()
        };
        let text = summary(&volume);
        assert!(text.contains("NTFS"));
        assert!(text.contains("PhysicalDrive0, PhysicalDrive2"));
    }
}
