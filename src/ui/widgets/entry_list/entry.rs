use super::{Column, ListRow};
use crate::{
    core::Entry,
    i18n::tr,
    query::Query,
    ui::{Tab, widgets::data_table::Order},
};
use std::cmp::Ordering;

pub struct Columns {
    pub tab: Tab,
    pub labels: [&'static str; 3],
    pub status_width: u16,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EntryKey {
    Name,
    Status,
    Detail,
    Source,
    Scope,
}

impl ListRow for Entry {
    type Layout = Columns;
    type Key = EntryKey;
    fn compare(a: &Self, b: &Self, order: Order<EntryKey>) -> Ordering {
        use EntryKey::*;
        match order.key {
            Name => order.compare(Some(&a.name), Some(&b.name)),
            Status => order.compare(Some(a.status.label()), Some(b.status.label())),
            Detail => order.compare(
                Some((&a.detail, a.status.native_service())),
                Some((&b.detail, b.status.native_service())),
            ),
            Source => order.compare(
                a.startup_info().map(|i| i.source),
                b.startup_info().map(|i| i.source),
            ),
            Scope => order.compare(
                a.startup_info().map(|i| i.scope),
                b.startup_info().map(|i| i.scope),
            ),
        }
    }
    fn query(text: &str) -> Query<Self> {
        Query::with_text_alias(text, Entry::STATUS, |entry| {
            Some(entry.status.label().into())
        })
    }
    fn is_item(&self) -> bool {
        !matches!(self.status, crate::core::EntryStatus::Missing(_))
    }
    fn same_item(&self, other: &Self) -> bool {
        self.name == other.name
            && self.detail == other.detail
            && self.startup_info().map(|i| (i.source, i.scope))
                == other.startup_info().map(|i| (i.source, i.scope))
    }
    fn summary(&self) -> String {
        format!("{}  {}", self.name, self.detail)
    }
    fn tab(layout: &Columns) -> Tab {
        layout.tab
    }
    fn columns(layout: Columns, width: u16) -> Vec<Column<Entry>> {
        use crate::common::clean_name;
        use EntryKey::*;
        use ratatui::layout::Constraint::{Fill, Length, Percentage};

        let [name, status, detail] = layout.labels.map(tr);
        let narrow = width < 54;
        let name_width = if narrow || layout.tab == Tab::Startup {
            Fill(1)
        } else {
            Percentage(37)
        };
        let status_width = Length(if narrow { 12 } else { layout.status_width });
        let mut columns = vec![
            Column::<Entry>::new(Name, name, name_width, |r, _| clean_name(&r.name)),
            Column::new(Status, status, status_width, |r, _| {
                clean_name(r.status.label())
            }),
        ];
        if narrow {
            return columns;
        }
        if layout.tab == Tab::Startup {
            columns.push(Column::new(Source, detail, Length(14), |r, _| {
                r.startup_info().map_or("—", |i| i.source).into()
            }));
            columns.push(Column::new(
                Scope,
                tr("startup.columns.scope"),
                Length(8),
                |r, _| r.startup_info().map_or("—", |i| i.scope).into(),
            ));
        } else {
            columns.push(Column::new(Detail, detail, Fill(1), |r, _| {
                match r.status.native_service() {
                    Some(native) => {
                        format!("{}  [{}]", clean_name(&r.detail), clean_name(native)).into()
                    }
                    None => clean_name(&r.detail),
                }
            }));
        }
        columns
    }
}
