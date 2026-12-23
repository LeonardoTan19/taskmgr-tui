use super::*;
use crate::common::clean_name;
use crate::ui::theme::palette;
pub(super) fn metric(
    d: &DomainView<Vec<crate::core::GpuInfo>, crate::collect::history::Usage>,
    item: Option<&Item>,
    window: Window,
) -> Metric {
    let id = match item {
        Some(Item::Device(id)) => Some(id.as_str()),
        _ => None,
    };

    let Some(rows) = d.data.as_ref().filter(|r| !r.is_empty()) else {
        return empty(Category::Gpu.title(), d);
    };
    let usage = |r: &[crate::core::GpuInfo]| {
        r.iter()
            .filter(|v| id.is_none_or(|i| v.id == i))
            .filter_map(|v| v.usage)
            .filter(|x| x.is_finite())
            .reduce(f32::max)
    };
    let detail = if let Some(v) = rows
        .iter()
        .find(|v| Some(v.id.as_str()) == id)
        .or_else(|| (rows.len() == 1).then(|| &rows[0]))
    {
        msg!(
            "performance.gpu.vram",
            device = clean_name(&v.name),
            id = clean_name(&v.id),
            usage = pct(v.usage),
            used = v.memory_used.map(bytes).unwrap_or_else(|| "—".into()),
            total = v.memory_total.map(bytes).unwrap_or_else(|| "—".into())
        )
    } else {
        msg!(
            "performance.gpu.peak_usage",
            count = rows.len(),
            usage = pct(usage(rows))
        )
    };
    Metric {
        detail,
        status: health(d),
        series: vec![series(
            window,
            d,
            Category::Gpu.title(),
            palette().accent,
            |r| r.selected(id).filter_map(|v| v.get()).reduce(f64::max),
        )],
        unit: Unit::Percent,
    }
}
