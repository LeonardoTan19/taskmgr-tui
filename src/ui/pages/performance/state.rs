use super::Category;
use crate::common::clean_name;
use crate::core::{DiskInfo, DiskKind, GpuInfo, NetworkInfo};
use crate::i18n::tr;
use crate::{collect::Snapshot, ui::PageAction};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PerformanceAction {
    Grid,
    Toggle,
    Left,
    Right,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Item {
    Core(usize),
    Ram,
    Swap,
    Device(String),
}

impl Item {
    pub(super) fn device_id(&self) -> Option<&str> {
        match self {
            Self::Device(id) => Some(id),
            _ => None,
        }
    }
}

pub(super) fn usage_percent(used: u64, total: u64) -> Option<f32> {
    if total == 0 || used > total {
        return None;
    }
    Some((100. * used as f64 / total as f64) as f32)
}

#[derive(Clone, Copy)]
pub(super) enum DiskReading {
    Capacity(u64),
    Usage(Option<f32>),
}

impl DiskReading {
    fn from_disk(disk: &DiskInfo) -> Self {
        if disk.layout.kind == DiskKind::Volume {
            let used = disk.total.saturating_sub(disk.available);
            Self::Usage(usage_percent(used, disk.total))
        } else {
            Self::Capacity(disk.total)
        }
    }
}

fn disk_label(disk: &DiskInfo) -> std::borrow::Cow<'_, str> {
    clean_name(disk.layout.short_name.as_deref().unwrap_or(&disk.name))
}

pub(super) struct Row {
    pub category: Category,
    pub item: Option<Item>,
    pub label: String,
    pub(super) count: usize,
    pub disk_reading: Option<DiskReading>,
    disk_parent: Option<usize>,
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
    pub(in crate::ui::pages) cpu_grid: bool,
    pub(super) grid_metrics: HashMap<usize, super::Metric>,
    pub(super) metrics: HashMap<usize, super::Metric>,
    pub(super) cards: Vec<(ratatui::layout::Rect, usize)>,
    pub(super) menu_height: usize,
    pub(super) card_height: usize,
    pub(in crate::ui) reuse_metric: bool,
    pub(in crate::ui::pages) frozen_at: Option<std::time::Instant>,
    pub(super) origin: Option<std::time::Instant>,
    pub(in crate::ui) next_column: Option<std::time::Instant>,
    pub(in crate::ui) window: Option<std::time::Duration>,
    pub(super) selected: usize,
    pub(super) rows: Vec<Row>,
    expanded: HashSet<Category>,
    expanded_disks: HashSet<String>,
    pub(super) offset: usize,
    pub(super) shortcuts: crate::ui::widgets::shortcuts::Shortcuts,
    pub(super) scroll: crate::ui::widgets::scroll::ScrollArea,
}

impl PerformancePage {
    fn group(
        &mut self,
        category: Category,
        children: impl ExactSizeIterator<Item = (Item, String)>,
    ) {
        if self.header(category, children.len()) {
            self.rows.extend(children.map(|(item, name)| Row {
                category,
                item: Some(item),
                label: name,
                count: 0,
                disk_reading: None,
                disk_parent: None,
            }));
        }
    }

    fn header(&mut self, category: Category, count: usize) -> bool {
        let name = category.title();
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
            disk_reading: None,
            disk_parent: None,
        });
        open
    }

    fn disk_rows(&mut self, disks: &[DiskInfo]) {
        let mut children = HashMap::<&str, Vec<&DiskInfo>>::new();
        let mut roots = Vec::new();
        for disk in disks {
            if let Some(parent) = disk.layout.parent.as_deref() {
                children.entry(parent).or_default().push(disk);
            } else {
                roots.push(disk);
            }
        }
        self.expanded_disks
            .retain(|id| children.contains_key(id.as_str()));
        if !self.header(Category::Disk, roots.len()) {
            return;
        }
        for disk in roots {
            let index = self.rows.len();
            let parts = children
                .get(disk.id.as_str())
                .map_or(&[][..], Vec::as_slice);
            let open = self.expanded_disks.contains(&disk.id);
            let marker = if open {
                "▾ "
            } else if parts.is_empty() {
                ""
            } else {
                "▸ "
            };
            self.rows.push(Row {
                category: Category::Disk,
                item: Some(Item::Device(disk.id.clone())),
                label: format!("{marker}{}", disk_label(disk)),
                count: parts.len(),
                disk_reading: Some(DiskReading::from_disk(disk)),
                disk_parent: None,
            });
            if !open {
                continue;
            }
            // Partitions and mounts expand together but retain their visual hierarchy.
            let mut append = |child: &DiskInfo, guide: &str, last: bool| {
                let branch = if last { "└─" } else { "├─" };
                self.rows.push(Row {
                    category: Category::Disk,
                    item: Some(Item::Device(child.id.clone())),
                    label: format!("{guide}{branch} {}", disk_label(child)),
                    count: 0,
                    disk_reading: Some(DiskReading::from_disk(child)),
                    disk_parent: Some(index),
                });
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
        for &category in Category::ORDER {
            match category {
                Cpu => self.group(
                    category,
                    (0..cores).map(|i| (Item::Core(i), msg!("performance.cpu.core", i = i))),
                ),
                Memory => self.group(
                    category,
                    [
                        (Item::Ram, tr("performance.memory.ram").into()),
                        (Item::Swap, tr("performance.memory.swap").into()),
                    ]
                    .into_iter(),
                ),
                Disk => self.disk_rows(s.disks.data.as_deref().map_or(&[], Vec::as_slice)),
                Network => {
                    let nets = s.networks.data.as_deref().map_or(&[][..], Vec::as_slice);
                    self.group(
                        category,
                        nets.iter().map(|v| {
                            (Item::Device(v.id.clone()), clean_name(&v.name).into_owned())
                        }),
                    );
                }
                Gpu => {
                    let gpus = s.gpus.data.as_deref().map_or(&[][..], Vec::as_slice);
                    self.group(
                        category,
                        gpus.iter().enumerate().map(|(i, v)| {
                            (
                                Item::Device(v.id.clone()),
                                format!("{i} · {}", clean_name(&v.name)),
                            )
                        }),
                    );
                }
            }
        }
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
                let category = row.category;
                if a != Grid {
                    self.menu_source = None;
                }
                if category == Category::Disk && row.item.is_some() {
                    let root = row.disk_parent.unwrap_or(self.selected);
                    let Some(Item::Device(id)) = &self.rows[root].item else {
                        return;
                    };
                    let open = self.expanded_disks.contains(id);
                    match a {
                        Left if row.disk_parent.is_some() => self.selected = root,
                        Left if !open => self.selected = parent,
                        Right if row.count == 0 => (),
                        Right if open => self.selected += 1,
                        Toggle | Left if open => {
                            self.expanded_disks.remove(id);
                            self.selected = root;
                        }
                        Toggle | Right if row.count > 0 => {
                            self.expanded_disks.insert(id.clone());
                        }
                        Toggle => {
                            self.expanded.remove(&category);
                            self.selected = parent;
                        }
                        _ => (),
                    }
                    return;
                }
                let open = self.expanded.contains(&category);
                match a {
                    Grid => {
                        if category == Category::Cpu {
                            self.cpu_grid = !self.cpu_grid;
                        }
                        self.selected
                    }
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
            PageAction::Related
            | PageAction::Filter(_)
            | PageAction::Toggle
            | PageAction::StartupDetail
            | PageAction::Header
            | PageAction::ColumnLeft
            | PageAction::ColumnRight
            | PageAction::Sort
            | PageAction::Processes(_) => return,
        };
    }
}
