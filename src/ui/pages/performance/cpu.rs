use super::*;
use crate::ui::theme::palette;
pub(super) fn metric(
    d: &DomainView<crate::core::SystemInfo, crate::collect::history::SystemPoint>,
    item: Option<&Item>,
    window: Window,
) -> Metric {
    let (name, i) = match item {
        Some(Item::Core(i)) => (msg!("performance.cpu.logical_core", i = i), Some(*i)),
        _ => (tr("performance.cpu.total").into(), None),
    };
    let value = |v: &crate::core::SystemInfo| match i {
        Some(i) => v.cores.get(i).copied().flatten(),
        None => v.cpu_percent,
    };
    Metric {
        detail: format!("{name}  {}", pct(d.data.as_deref().and_then(value))),
        status: health(d),
        series: vec![series(
            window,
            d,
            Category::Cpu.title(),
            palette().accent,
            |v| match i {
                Some(i) => v.cores.get(i)?.get(),
                None => v.cpu_percent.get(),
            },
        )],
        unit: Unit::Percent,
    }
}
