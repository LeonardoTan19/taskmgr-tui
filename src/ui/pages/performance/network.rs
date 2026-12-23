use super::*;
use crate::common::clean_name;
use crate::ui::theme::palette;
pub(super) fn metric(
    d: &DomainView<Vec<crate::core::NetworkInfo>, crate::collect::history::Rates>,
    item: Option<&Item>,
    window: Window,
) -> Metric {
    let id = match item {
        Some(Item::Device(id)) => Some(id.as_str()),
        _ => None,
    };

    let Some(rows) = d.data.as_ref().filter(|r| !r.is_empty()) else {
        return empty(Category::Network.title(), d);
    };
    let rx = |r: &[crate::core::NetworkInfo]| {
        peak(
            r.iter()
                .filter(|v| id.is_none_or(|i| v.id == i))
                .map(|v| v.rx_bps),
        )
    };
    let tx = |r: &[crate::core::NetworkInfo]| {
        peak(
            r.iter()
                .filter(|v| id.is_none_or(|i| v.id == i))
                .map(|v| v.tx_bps),
        )
    };
    let name = rows.iter().find(|v| Some(v.id.as_str()) == id).map_or_else(
        || msg!("performance.network.peaks", count = rows.len()),
        |v| clean_name(&v.name).into_owned(),
    );
    Metric {
        detail: msg!(
            "performance.network.traffic",
            name = name,
            received = rate(rx(rows)),
            sent = rate(tx(rows))
        ),
        status: health(d),
        series: vec![
            series(
                window,
                d,
                tr("performance.network.receive"),
                palette().accent,
                |r| peak(r.selected(id).map(|pair| pair[0])).map(|v| v as f64),
            ),
            series(
                window,
                d,
                tr("performance.network.send"),
                palette().secondary,
                |r| peak(r.selected(id).map(|pair| pair[1])).map(|v| v as f64),
            ),
        ],
        unit: Unit::Rate,
    }
}
