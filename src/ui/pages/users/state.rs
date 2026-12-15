use crate::ui::widgets::entry_list::EntryList;

#[derive(Default)]
pub(in crate::ui::pages) struct UsersPage {
    pub(super) list: EntryList,
}
