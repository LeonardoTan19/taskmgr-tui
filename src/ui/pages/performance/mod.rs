//! Read-only performance explorer.
mod cpu;
mod disk;
mod gpu;
mod memory;
mod network;
mod overview;
mod state;
mod view;
use crate::{
    collect::{DomainView, SampleState},
    common::bytes,
    i18n::tr,
    ui::{
        PageAction, PageCtx,
        text::{pct, rate},
        widgets::status_bar,
    },
};
use ratatui::{Frame, style::Color};
use state::{Item, Row};
pub use state::{PerformanceAction, PerformancePage};
use status_bar::health;
use std::time::{Duration, Instant};

use crate::ui::widgets::metric_card::{Metric, Series, Unit, Window};

macro_rules! categories {
    ($($category:ident => $module:ident($domain:ident), $label:expr;)+) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub(super) enum Category { $($category,)+ }

        impl Category {
            const ORDER: &[Self] = &[$(Self::$category,)+];

            fn title(self) -> &'static str {
                match self { $(Self::$category => $label,)+ }
            }

            fn age(self, s: &crate::collect::Snapshot) -> Option<Duration> {
                match self { $(Self::$category => status_bar::age(&s.$domain),)+ }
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

use crate::core::DiskInfo;
use std::collections::HashMap;

pub(super) struct DiskTree<'a> {
    pub(super) roots: Vec<&'a DiskInfo>,
    children: HashMap<&'a str, Vec<&'a DiskInfo>>,
}

impl<'a> DiskTree<'a> {
    pub(super) fn new(disks: &'a [DiskInfo]) -> Self {
        let mut children = HashMap::<&str, Vec<&DiskInfo>>::new();
        let mut roots = Vec::new();
        for disk in disks {
            if let Some(parent) = disk.layout.parent.as_deref() {
                children.entry(parent).or_default().push(disk);
            } else {
                roots.push(disk);
            }
        }
        Self { roots, children }
    }

    pub(super) fn descendants(
        &self,
        disk: &DiskInfo,
        mut append: impl FnMut(&'a DiskInfo, &str, bool),
    ) {
        let children = &self.children;
        let Some(parts) = children.get(disk.id.as_str()) else {
            return;
        };
        for (i, part) in parts.iter().enumerate() {
            let last = i + 1 == parts.len();
            append(part, "", last);
            if let Some(volumes) = children.get(part.id.as_str()) {
                let guide = if last { "  " } else { "│ " };
                for (j, volume) in volumes.iter().enumerate() {
                    append(volume, guide, j + 1 == volumes.len());
                }
            }
        }
    }
}

impl PerformancePage {
    pub(in crate::ui) fn status_age(&self, s: &crate::collect::Snapshot) -> Option<u64> {
        self.rows
            .get(self.selected)?
            .category
            .age(s)
            .map(|age| age.as_secs())
            .or_else(|| {
                // The cards only display a warning marker. Redraw on each
                // transition to stale even when the selected domain is idle.
                let stale = self
                    .cards
                    .iter()
                    .filter(|&&(_, i)| self.rows[i].category.age(s).is_some())
                    .count();
                (stale != 0).then_some(stale as u64)
            })
    }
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

/// Extract visible samples newest first, preserving missing readings as gaps.
pub fn chart_points<T, H>(
    d: &DomainView<T, H>,
    now: Instant,
    span: Duration,
    value: impl Fn(&H) -> Option<f64>,
) -> Vec<(Instant, Option<f64>)> {
    // Failed reads retain the previous snapshot without publishing a history point.
    let interrupted = matches!(d.state, SampleState::Failed(_) | SampleState::Stopped);
    let samples = d
        .history
        .iter()
        .rev()
        .take_while(|(t, _)| now.saturating_duration_since(*t) <= span)
        .map(|(t, v)| (*t, value(v).filter(|x| x.is_finite())));
    interrupted
        .then_some((now, None))
        .into_iter()
        .chain(samples)
        .collect()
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
        readings: ["—".into(), String::new()],
        series: vec![],
        unit: Unit::Rate,
    }
}
#[cfg(test)]
mod tests;

impl crate::ui::Page for PerformancePage {
    fn input(&self) -> crate::ui::PageInput<'_> {
        crate::ui::PageInput {
            scroll: Some(&self.scroll),
            regions: Some(&self.cards),
            ..crate::ui::PageInput::new(&self.shortcuts, crate::config::keys::Focus::Performance)
        }
    }
    fn mouse(&mut self, event: crossterm::event::MouseEvent) -> bool {
        self.menu_mouse(event)
    }
    fn handle(&mut self, action: PageAction, _: &PageCtx<'_>) -> Option<crate::ui::PageIntent> {
        self.handle(action);
        None
    }
    fn draw(&mut self, frame: &mut Frame<'_>, ctx: &PageCtx<'_>) {
        self.draw(frame, ctx)
    }
}
