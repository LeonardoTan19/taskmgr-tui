mod state;
#[cfg(test)]
mod tests;
mod view;

use crate::config::editor::{CaptureMode, Editor};
use ratatui::widgets::ListState;

struct Category {
    name: String,
    // Only editable fields participate in navigation.
    rows: Vec<(usize, usize)>,
}

pub(crate) struct SettingsPage {
    pub(crate) editor: Editor,
    menu: Vec<Category>,
    category: usize,
    categories: ListState,
    row: usize,
    list: ListState,
    sidebar: crate::ui::widgets::scroll::ScrollArea,
    fields: crate::ui::widgets::scroll::ScrollArea,
    pub(super) shortcuts: crate::ui::widgets::shortcuts::Shortcuts,
    field_area: ratatui::layout::Rect,
    field_lines: Vec<usize>,
    draft: Option<Draft>,
    error: Option<String>,
    unknown_keys: Vec<String>,
    confirm_unknown: bool,
    pub(crate) history_status: Option<crate::history::HistoryStatus>,
    confirm_clear_history: bool,
    pub(crate) readonly: bool,
}

enum Draft {
    Text(crate::ui::widgets::editor::TextInput),
    Choice(String),
    Capture(CaptureMode),
    ConfirmEsc(CaptureMode),
}

pub(crate) enum Outcome {
    Stay,
    Close,
    Save(usize, usize, String),
    Capture(usize, usize, crate::config::keys::Chord, CaptureMode),
    Reset(usize, usize),
    DeleteUnknown,
    ClearHistory,
}

fn label(section: &str, path: &str, fallback: &str) -> String {
    crate::i18n::tr_owned(&format!("settings.{section}.{path}"))
        .unwrap_or_else(|| crate::common::clean_name(fallback).into_owned())
}

fn field_label(path: &str) -> String {
    let Some((section, key)) = path.rsplit_once('.') else {
        return path.to_owned();
    };
    let display_section = if section == "history" && matches!(key, "points" | "window") {
        "performance"
    } else {
        section
    };
    let group = display_section
        .strip_prefix("keybindings.")
        .unwrap_or(display_section);
    format!(
        "{} › {}",
        label(
            "groups",
            display_section,
            if group.is_empty() { "TOML" } else { group }
        ),
        label("fields", path, key)
    )
}
