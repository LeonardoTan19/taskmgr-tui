use super::*;
use crate::ui::theme::palette;
pub(super) fn metric(
    d: &DomainView<crate::core::SystemInfo, crate::collect::history::SystemPoint>,
    item: Option<&Item>,
    window: Window,
) -> Metric {
    let mut curves = vec![];
    if item != Some(&Item::Swap) {
        curves.push(series(
            window,
            d,
            tr("performance.memory.ram"),
            Category::Memory.color(),
            |v| Some(v.memory_used as f64),
        ))
    }
    if item != Some(&Item::Ram) {
        curves.push(series(
            window,
            d,
            tr("performance.memory.swap"),
            palette().accent,
            |v| Some(v.swap_used as f64),
        ))
    }
    let detail = d
        .data
        .as_ref()
        .map(|v| {
            let ram = msg!(
                "performance.memory.ram_detail",
                used = bytes(v.memory_used),
                total = bytes(v.memory_total),
                free = bytes(v.memory_available)
            );
            let swap = msg!(
                "performance.memory.swap_detail",
                used = bytes(v.swap_used),
                total = bytes(v.swap_total)
            );
            match item {
                Some(Item::Ram) => ram,
                Some(Item::Swap) => swap,
                _ => format!("{ram}\n{swap}"),
            }
        })
        .unwrap_or_else(|| tr("performance.memory.empty").into());
    let max = d.data.as_ref().map_or(0, |v| match item {
        Some(Item::Ram) => v.memory_total,
        Some(Item::Swap) => v.swap_total,
        _ => v.memory_total.max(v.swap_total),
    }) as f64;
    Metric {
        detail,
        readings: [
            pct(d.data.as_ref().and_then(|v| v.memory_percent())),
            d.data
                .as_ref()
                .filter(|v| v.memory_percent().is_some())
                .map(|v| bytes(v.memory_used))
                .unwrap_or_default(),
        ],
        status: health(d),
        series: curves,
        unit: Unit::Bytes(max),
    }
}
