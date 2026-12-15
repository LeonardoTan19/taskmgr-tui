use crate::ui::widgets::entry_list::EntryList;

#[derive(Default)]
pub(in crate::ui::pages) struct StartupPage {
    pub(super) list: EntryList,
    pub(super) confirm_visible: bool,
}
