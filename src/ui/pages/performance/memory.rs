use super::*;
use crate::ui::theme::palette;
pub(super) fn metric(
    d: &DomainView<crate::core::SystemInfo, crate::collect::history::SystemPoint>,
    item: Option<&Item>,
    window: Window,
) -> Metric {
    let mut curves = vec![];
    if item != Some(&Item::Swap) {
        curves.push(series(window, d, tr("perf.ram"), palette().accent, |v| {
            Some(v.memory_used as f64)
        }))
    }
    if item != Some(&Item::Ram) {
        curves.push(series(
            window,
            d,
            tr("perf.swap"),
            palette().secondary,
            |v| Some(v.swap_used as f64),
        ))
    }
    let detail = d
        .data
        .as_ref()
        .map(|v| {
            let ram = msg!(
                "perf.memory",
                used = bytes(v.memory_used),
                total = bytes(v.memory_total),
                free = bytes(v.memory_available)
            );
            let swap = msg!(
                "perf.swap_detail",
                used = bytes(v.swap_used),
                total = bytes(v.swap_total)
            );
            match item {
                Some(Item::Ram) => ram,
                Some(Item::Swap) => swap,
                _ => format!("{ram}\n{swap}"),
            }
        })
        .unwrap_or_else(|| tr("perf.no_memory").into());
    let max = d
        .data
        .as_ref()
        .map_or(0, |v| match item {
            Some(Item::Ram) => v.memory_total,
            Some(Item::Swap) => v.swap_total,
            _ => v.memory_total.max(v.swap_total),
        }) as f64;
    Metric {
        detail,
        status: health(d),
        series: curves,
        unit: Unit::Bytes(max),
    }
}
