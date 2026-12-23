//! Read-only performance explorer.
mod cpu;
mod disk;
mod gpu;
mod memory;
mod network;
mod state;
mod view;
use crate::{
    collect::{DomainView, SampleState},
    common::bytes,
    i18n::tr,
    ui::{PageAction, PageCtx, widgets::status_bar},
};
use ratatui::{Frame, style::Color};
use state::{Item, Row};
pub use state::{PerformanceAction, PerformancePage};
use std::time::{Duration, Instant};

struct Metric {
    detail: String,
    status: String,
    series: Vec<Series>,
    unit: Unit,
}
enum Unit {
    Percent,
    Bytes(f64),
    Rate,
}
struct Series {
    color: Color,
    name: &'static str,

    values: Vec<(Instant, f64)>,
}

fn visible_age<T, H>(domain: &DomainView<T, H>) -> Option<Duration> {
    domain.sampled_instant.map(|t| t.elapsed()).filter(|age| {
        domain.state != SampleState::Ready || *age > domain.interval.saturating_mul(3)
    })
}

macro_rules! categories {
    ($($category:ident => $module:ident($domain:ident), $label:expr;)+) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        enum Category { $($category,)+ }

        impl Category {
            const ORDER: &[Self] = &[$(Self::$category,)+];

            fn title(self) -> &'static str {
                match self { $(Self::$category => $label,)+ }
            }

            fn age(self, s: &crate::collect::Snapshot) -> Option<Duration> {
                match self { $(Self::$category => visible_age(&s.$domain),)+ }
            }
        }

        fn metric(s: &crate::collect::Snapshot, row: &Row, window: Window) -> Metric {
            match row.category {
                $(Category::$category => $module::metric(&s.$domain, row.item.as_ref(), window),)+
            }
        }
    };
}

categories! {
    Cpu => cpu(system), "CPU";
    Memory => memory(system), tr("performance.memory.label");
    Disk => disk(disks), tr("performance.disk.label");
    Network => network(networks), tr("performance.network.label");
    Gpu => gpu(gpus), "GPU";
}

impl PerformancePage {
    pub(in crate::ui) fn status_age(&self, s: &crate::collect::Snapshot) -> Option<u64> {
        self.rows
            .get(self.selected)?
            .category
            .age(s)
            .map(|age| age.as_secs())
    }
}

fn health<T, H>(domain: &DomainView<T, H>) -> String {
    if let Some(text) = status_bar::health(domain) {
        return text;
    }
    let state = tr("sampling.ready");
    if let Some(age) = visible_age(domain) {
        return format!(
            "{state}{}",
            msg!("sampling.last_updated", seconds = age.as_secs())
        );
    }
    msg!(
        "sampling.interval",
        state = state,
        interval = format!("{:?}", domain.interval)
    )
}
#[derive(Clone, Copy)]
struct Window {
    origin: Instant,
    now: Instant,
    span: Duration,
}
fn series<T, H>(
    window: Window,
    d: &DomainView<T, H>,
    name: &'static str,
    color: Color,
    value: impl Fn(&H) -> Option<f64>,
) -> Series {
    Series {
        name,
        color,
        values: chart_points(d, window.now, window.span, value),
    }
}

/// Extract visible samples newest first, skipping missing and non-finite readings.
pub fn chart_points<T, H>(
    d: &DomainView<T, H>,
    now: Instant,
    span: Duration,
    value: impl Fn(&H) -> Option<f64>,
) -> Vec<(Instant, f64)> {
    d.history
        .iter()
        .rev()
        .take_while(|(t, _)| now.saturating_duration_since(*t) <= span)
        .filter_map(|(t, v)| value(v).filter(|x| x.is_finite()).map(|v| (*t, v)))
        .collect()
}

fn pct(v: Option<f32>) -> String {
    v.filter(|x| x.is_finite())
        .map(|v| format!("{v:.1}%"))
        .unwrap_or_else(|| "—".into())
}
fn rate(v: Option<u64>) -> String {
    v.map(|v| format!("{}/s", bytes(v)))
        .unwrap_or_else(|| "—".into())
}
// A group shows the highest observed value per metric, never a sum of
// potentially overlapping mount points or virtual interfaces.
fn peak<T: Ord>(values: impl Iterator<Item = Option<T>>) -> Option<T> {
    values.flatten().max()
}

fn empty<T, H>(name: &str, d: &DomainView<Vec<T>, H>) -> Metric {
    Metric {
        detail: if matches!(d.state, SampleState::Ready) {
            msg!("performance.no_devices", name = name)
        } else {
            msg!("performance.empty", name = name)
        },
        status: health(d),
        series: vec![],
        unit: Unit::Rate,
    }
}
#[cfg(test)]
mod tests;

impl crate::ui::Page for PerformancePage {
    fn shortcut(&self, x: u16, y: u16) -> Option<crate::ui::Control> {
        self.shortcuts.at(x, y)
    }
    fn advance_footer(&mut self, event: crossterm::event::MouseEvent) -> bool {
        self.shortcuts.advance(event)
    }
    fn mouse(&mut self, event: crossterm::event::MouseEvent) -> bool {
        let Some(hit) = self.scroll.hit(event, self.selected) else {
            return false;
        };
        self.offset = hit.offset;
        self.selected = hit.index;
        if hit.clicked && self.rows[hit.index].count > 0 {
            self.handle(PageAction::Performance(PerformanceAction::Toggle));
        }
        true
    }
    fn focus(&self) -> crate::config::keys::Focus {
        use crate::config::keys::Focus;
        Focus::Performance
    }
    fn handle(&mut self, action: PageAction, _: &PageCtx<'_>) -> Option<crate::ui::PageIntent> {
        self.handle(action);
        None
    }
    fn draw(&mut self, frame: &mut Frame<'_>, ctx: &PageCtx<'_>) {
        self.draw(frame, ctx)
    }
}
