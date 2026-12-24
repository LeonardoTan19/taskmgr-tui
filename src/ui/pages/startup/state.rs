use crate::ui::widgets::entry_list::EntryList;

#[derive(Default)]
pub(in crate::ui::pages) struct StartupPage {
    pub(super) details: bool,
    pub(super) offset: usize,
    pub(super) height: usize,
    pub(super) lines: usize,
    pub(super) list: EntryList,
    pub(super) confirm_visible: bool,
}
