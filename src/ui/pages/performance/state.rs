use crate::common::clean_name;
use crate::core::{DiskInfo, GpuInfo, NetworkInfo};
use crate::i18n::tr;
use crate::{collect::Snapshot, ui::PageAction};
use std::{collections::HashSet, sync::Arc};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PerformanceAction {
    Toggle,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Category {
    Cpu,
    Memory,
    Disk,
    Network,
    Gpu,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Item {
    Core(usize),
    Ram,
    Swap,
    Device(String),
}

pub(super) struct Row {
    pub category: Category,
    pub item: Option<Item>,
    pub label: String,
    count: usize,
}

// CPU samples change frequently, but only the core count affects the menu.
// Retain device snapshots so pointer comparisons also detect replacements.
struct MenuSource {
    locale: &'static str,
    cores: usize,
    disks: Option<Arc<Vec<DiskInfo>>>,
    networks: Option<Arc<Vec<NetworkInfo>>>,
    gpus: Option<Arc<Vec<GpuInfo>>>,
}

impl MenuSource {
    fn matches(&self, s: &Snapshot, cores: usize) -> bool {
        use crate::collect::same_data;
        self.locale == crate::i18n::locale()
            && self.cores == cores
            && same_data(&self.disks, &s.disks.data)
            && same_data(&self.networks, &s.networks.data)
            && same_data(&self.gpus, &s.gpus.data)
    }
}

#[derive(Default)]
pub struct PerformancePage {
    menu_source: Option<MenuSource>,
    pub(super) last_metric: Option<super::Metric>,
    pub(in crate::ui) reuse_metric: bool,
    pub(super) origin: Option<std::time::Instant>,
    pub(in crate::ui) next_column: Option<std::time::Instant>,
    pub(in crate::ui) window: Option<std::time::Duration>,
    pub(super) selected: usize,
    pub(super) rows: Vec<Row>,
    expanded: HashSet<Category>,
    pub(super) offset: usize,
    pub(super) shortcuts: crate::ui::widgets::chrome::Shortcuts,
    pub(super) scroll: crate::ui::widgets::scroll::ScrollArea,
}

impl PerformancePage {
    fn group(
        &mut self,
        category: Category,
        name: &str,
        children: impl ExactSizeIterator<Item = (Item, String)>,
    ) {
        let count = children.len();
        let open = self.expanded.contains(&category);
        let label = if count == 0 {
            format!("  {name}")
        } else {
            format!("{} {name} ({count})", if open { "▾" } else { "▸" })
        };
        self.rows.push(Row {
            category,
            item: None,
            label,
            count,
        });
        if open {
            self.rows.extend(children.map(|(item, name)| Row {
                category,
                item: Some(item),
                label: format!("    {name}"),
                count: 0,
            }));
        }
    }

    pub(super) fn update(&mut self, s: &Snapshot) {
        use Category::*;
        // Keep the same device selected across hotplug, reordering and tab changes.
        let cores = s.system.data.as_ref().map_or(0, |v| v.cores.len());
        if self
            .menu_source
            .as_ref()
            .is_some_and(|source| source.matches(s, cores))
        {
            return;
        }
        self.menu_source = Some(MenuSource {
            locale: crate::i18n::locale(),
            cores,
            disks: s.disks.data.clone(),
            networks: s.networks.data.clone(),
            gpus: s.gpus.data.clone(),
        });
        let old = std::mem::take(&mut self.rows);
        self.group(
            Cpu,
            "CPU",
            (0..cores).map(|i| (Item::Core(i), msg!("perf.core", i = i))),
        );
        self.group(
            Memory,
            tr("column.memory"),
            [
                (Item::Ram, tr("perf.ram").into()),
                (Item::Swap, tr("perf.swap").into()),
            ]
            .into_iter(),
        );
        let disks = s.disks.data.as_deref().map_or(&[][..], Vec::as_slice);
        self.group(
            Disk,
            tr("perf.disk"),
            disks
                .iter()
                .map(|v| (Item::Device(v.id.clone()), clean_name(&v.name).into_owned())),
        );
        let nets = s.networks.data.as_deref().map_or(&[][..], Vec::as_slice);
        self.group(
            Network,
            tr("perf.network"),
            nets.iter()
                .map(|v| (Item::Device(v.id.clone()), clean_name(&v.name).into_owned())),
        );
        let gpus = s.gpus.data.as_deref().map_or(&[][..], Vec::as_slice);
        self.group(
            Gpu,
            "GPU",
            gpus.iter().enumerate().map(|(i, v)| {
                (
                    Item::Device(v.id.clone()),
                    format!("{i} · {}", clean_name(&v.name)),
                )
            }),
        );
        if let Some(previous) = old.get(self.selected) {
            self.selected = self
                .rows
                .iter()
                .position(|r| r.category == previous.category && r.item == previous.item)
                .or_else(|| {
                    self.rows
                        .iter()
                        .position(|r| r.category == previous.category)
                })
                .unwrap_or(0);
        }
        self.selected = self.selected.min(self.rows.len() - 1);
    }

    pub fn handle(&mut self, action: PageAction) {
        let Some(row) = self.rows.get(self.selected) else {
            return;
        };
        let end = self.rows.len() - 1;
        let parent = self
            .rows
            .iter()
            .position(|r| r.category == row.category)
            .unwrap_or(0);
        self.selected = match action {
            PageAction::Up => self.selected.saturating_sub(1),
            PageAction::Down => (self.selected + 1).min(end),
            PageAction::Home => 0,
            PageAction::End => end,
            PageAction::PageUp => self.rows[..self.selected]
                .iter()
                .rposition(|r| r.item.is_none())
                .unwrap_or(0),
            PageAction::PageDown => self
                .rows
                .iter()
                .enumerate()
                .skip(self.selected + 1)
                .find(|(_, r)| r.item.is_none())
                .map_or(self.selected, |(i, _)| i),
            PageAction::Performance(a) => {
                use PerformanceAction::*;
                self.menu_source = None;
                let category = row.category;
                let open = self.expanded.contains(&category);
                match a {
                    Left if row.item.is_some() => parent,
                    Right if row.count == 0 => self.selected,
                    Right => {
                        if self.expanded.insert(category) {
                            parent
                        } else {
                            (self.selected + 1).min(end)
                        }
                    }
                    Toggle if row.item.is_none() && row.count == 0 => self.selected,
                    Toggle if !open => {
                        self.expanded.insert(category);
                        parent
                    }

                    Toggle | Left => {
                        self.expanded.remove(&category);
                        parent
                    }
                }
            }
            PageAction::Filter(_) | PageAction::Toggle | PageAction::Processes(_) => return,
        };
    }
}
