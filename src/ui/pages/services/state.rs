use crate::ui::widgets::entry_list::EntryList;

pub(in crate::ui::pages) struct ServicesPage {
    pub(super) list: EntryList,
    pub(super) confirm_visible: bool,
}

impl Default for ServicesPage {
    fn default() -> Self {
        let mut list = EntryList::default();
        list.filter.suggestion_fields = Some(crate::core::Entry::SERVICE_FIELDS);
        Self {
            list,
            confirm_visible: false,
        }
    }
}
