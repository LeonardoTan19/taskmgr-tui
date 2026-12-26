//! One read-only view of the controls and focus of the last rendered page.
use super::{data_table::DataTable, scroll::ScrollArea, shortcuts::Shortcuts};
use crate::config::keys::Focus;
use ratatui::layout::Rect;

pub fn region<T>(items: &[(Rect, T)], x: u16, y: u16) -> Option<(usize, Rect)> {
    items
        .iter()
        .enumerate()
        .find(|(_, (r, _))| r.contains((x, y).into()))
        .map(|(i, (r, _))| (i, *r))
}

pub trait Regions {
    fn at(&self, x: u16, y: u16) -> Option<Rect>;
}
impl<T> Regions for Vec<(Rect, T)> {
    fn at(&self, x: u16, y: u16) -> Option<Rect> {
        region(self, x, y).map(|(_, r)| r)
    }
}

pub struct PageInput<'a> {
    pub shortcuts: &'a Shortcuts,
    pub focus: Focus,
    pub editing: bool,
    pub confirming: bool,
    pub scroll: Option<&'a ScrollArea>,
    pub header_row: Option<u16>,
    pub regions: Option<&'a dyn Regions>,
}
impl<'a> PageInput<'a> {
    pub fn new(shortcuts: &'a Shortcuts, focus: Focus) -> Self {
        Self {
            shortcuts,
            focus,
            editing: false,
            confirming: false,
            scroll: None,
            header_row: None,
            regions: None,
        }
    }
    pub fn table<K>(
        shortcuts: &'a Shortcuts,
        table: &'a DataTable<K>,
        focus: Focus,
        editing: bool,
        confirming: bool,
    ) -> Self {
        Self {
            shortcuts,
            focus: if table.focused.is_some() {
                Focus::Header
            } else {
                focus
            },
            editing,
            confirming,
            scroll: Some(&table.scroll),
            header_row: table.columns.first().map(|(r, _)| r.bottom() - 1),
            regions: Some(table),
        }
    }
    pub fn body(&self, x: u16, y: u16) -> Option<Rect> {
        self.regions
            .and_then(|r| r.at(x, y))
            .or_else(|| self.scroll?.row_at(x, y))
    }
}
