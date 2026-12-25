use super::*;
use crate::ui::testing::{TestTerminal, test_terminal};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

enum ResultState {
    Stay,
    Close,
    Saved,
}

impl SettingsPage {
    fn handle(&mut self, key: KeyEvent) -> ResultState {
        use crate::config::keys::{self, Chord};
        let binding = self
            .focus()
            .and_then(|focus| keys::resolve(Chord::event(key), focus));
        let intent = self.input(key, binding);
        self.finish(intent)
    }

    fn click(&mut self, control: crate::ui::Control) -> ResultState {
        let intent = self.control(control);
        self.finish(intent)
    }

    fn finish(&mut self, intent: Outcome) -> ResultState {
        if matches!(intent, Outcome::Close) {
            ResultState::Close
        } else if crate::app::save_setting(self, intent) {
            ResultState::Saved
        } else {
            ResultState::Stay
        }
    }
}

#[test]
fn cancel_save_and_scroll() {
    crate::i18n::select("zh-CN");
    use KeyCode::*;
    let dir = std::env::temp_dir().join(format!("taskmgr-page-{}", std::process::id()));
    let path = dir.join("config.toml");
    let mut page = SettingsPage::new(Editor::open(Some(&path)).unwrap());
    let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
    for code in [Right, Right, Right, Right, Down, Enter, Right, Esc] {
        page.handle(key(code));
    }
    assert!(!path.exists());
    for code in [Enter, Right] {
        page.handle(key(code));
    }
    assert!(matches!(&page.draft, Some(Draft::Choice(text)) if text == "amber"));
    assert!(!path.exists());
    let intent = page.input(key(Enter), None);
    assert!(matches!(intent, Outcome::Save(..)));
    assert!(page.draft.is_some());
    assert!(!path.exists());
    assert!(crate::app::save_setting(&mut page, intent));
    assert_eq!(
        crate::config::Settings::load(Some(&path), true).theme,
        "amber"
    );
    page.handle(key(Tab));
    page.handle(key(End));
    for (w, h) in [(1, 1), (80, 8)] {
        let mut terminal = test_terminal(w, h);
        terminal.draw(|frame| page.draw(frame, None)).unwrap();
        if w == 80 {
            assert!(
                terminal
                    .backend()
                    .to_string()
                    .contains("日志 › 日志保留天数")
            );
        }
    }
    assert!(matches!(page.handle(key(Esc)), ResultState::Close));
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn capture_retries_conflicts_then_saves_primary_and_keeps_aliases() {
    crate::i18n::select("zh-CN");
    use KeyCode::*;
    use crossterm::event::KeyEventKind;
    let path = std::env::temp_dir().join(format!("taskmgr-capture-{}.toml", std::process::id()));
    let mut page = SettingsPage::new(Editor::open(Some(&path)).unwrap());
    for code in [Left, Down, Down, Enter] {
        page.handle(code.into());
    }
    assert!(matches!(
        page.draft,
        Some(Draft::Capture(CaptureMode::Replace))
    ));
    for kind in [KeyEventKind::Repeat, KeyEventKind::Release] {
        let event = KeyEvent::new_with_kind(F(10), KeyModifiers::NONE, kind);
        assert!(matches!(page.handle(event), ResultState::Stay));
    }
    for (code, path_name) in [
        (Char('q'), "全局 › 退出"),
        (Char('k'), "列表 › 上移"),
        (Delete, "进程 › 结束进程"),
    ] {
        assert!(matches!(page.handle(code.into()), ResultState::Stay));
        assert!(page.error.as_deref().unwrap().contains(path_name));
        assert!(matches!(
            page.draft,
            Some(Draft::Capture(CaptureMode::Replace))
        ));
        assert!(!path.exists());
    }
    let back = KeyEvent::new(Left, KeyModifiers::ALT);
    assert!(matches!(page.handle(back), ResultState::Stay));
    assert!(page.error.as_deref().unwrap().contains("全局 › 后退"));
    let combo = KeyEvent::new(Up, KeyModifiers::ALT);
    assert!(matches!(page.handle(combo), ResultState::Saved));
    assert!(page.draft.is_none() && page.error.is_none());
    let saved = std::fs::read_to_string(&path)
        .unwrap()
        .parse::<toml::Table>()
        .unwrap();
    let keys = &saved["keybindings"]["global"]["refresh"];
    assert_eq!(keys[0].as_str(), Some("Alt+Up"));
    assert_eq!(keys[1].as_str(), Some("F5"));
    std::fs::remove_file(path).unwrap();
}

#[test]
fn capture_checks_same_group_and_global_but_allows_unrelated_pages() {
    crate::i18n::select("zh-CN");
    use KeyCode::*;
    let path =
        std::env::temp_dir().join(format!("taskmgr-capture-local-{}.toml", std::process::id()));
    let original = "[keybindings.global]\nquit = 'z'\n";
    std::fs::write(&path, original).unwrap();
    let mut page = SettingsPage::new(Editor::open(Some(&path)).unwrap());
    page.handle(Left.into());
    page.row = page.menu[page.category]
        .rows
        .iter()
        .position(|&(g, f)| {
            let group = &page.editor.groups[g];
            group.name == "keybindings.processes" && group.fields[f].key == "tree"
        })
        .unwrap();
    page.handle(Enter.into());
    for (code, owner) in [
        (Char('z'), "全局 › 退出"),
        (Char('x'), "进程 › 结束进程"),
        (Char('j'), "列表 › 下移"),
    ] {
        page.handle(code.into());
        assert!(page.error.as_deref().unwrap().contains(owner));
    }
    page.handle(Esc.into());
    page.handle(Enter.into());
    assert!(page.error.as_deref().unwrap().contains("列表 › 清除"));
    page.handle(Esc.into());
    page.handle(Esc.into());
    assert!(page.draft.is_none() && page.error.is_none());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    page.handle(Enter.into());
    assert!(matches!(page.handle(Right.into()), ResultState::Saved));
    let saved = std::fs::read_to_string(&path)
        .unwrap()
        .parse::<toml::Table>()
        .unwrap();
    assert_eq!(
        saved["keybindings"]["processes"]["tree"].as_str(),
        Some("Right")
    );
    page.row = page.menu[page.category]
        .rows
        .iter()
        .position(|&(g, _)| page.editor.groups[g].name == "keybindings.startup")
        .unwrap();
    page.handle(Enter.into());
    assert!(matches!(page.handle(Char('t').into()), ResultState::Saved));
    let saved = std::fs::read_to_string(&path)
        .unwrap()
        .parse::<toml::Table>()
        .unwrap();
    assert_eq!(
        saved["keybindings"]["startup"]["toggle"].as_str(),
        Some("t")
    );
    std::fs::remove_file(path).unwrap();
}

#[test]
fn insert_appends_and_delete_removes_only_the_current_override() {
    crate::i18n::select("zh-CN");
    use KeyCode::*;
    let path = std::env::temp_dir().join(format!("taskmgr-append-{}.toml", std::process::id()));
    let mut page = SettingsPage::new(Editor::open(Some(&path)).unwrap());
    page.handle(Left.into());
    assert!(matches!(page.handle(Delete.into()), ResultState::Stay));
    assert!(!path.exists());
    page.handle(Insert.into());
    page.handle(Char('q').into());
    assert_eq!(
        page.error.as_deref(),
        Some(crate::i18n::tr("settings.shortcuts.duplicate"))
    );
    page.handle(F(5).into());
    assert!(page.error.as_deref().unwrap().contains("全局 › 刷新"));
    assert!(!path.exists());
    assert!(matches!(page.handle(F(8).into()), ResultState::Saved));
    page.handle(Insert.into());
    assert!(matches!(page.handle(Insert.into()), ResultState::Stay));
    assert!(page.error.as_deref().unwrap().contains("设置 › 添加按键"));
    assert!(matches!(page.handle(F(9).into()), ResultState::Saved));
    let read = || {
        std::fs::read_to_string(&path)
            .unwrap()
            .parse::<toml::Table>()
            .unwrap()
    };
    let stored = read();
    let quit = stored["keybindings"]["global"]["quit"].as_array().unwrap();
    assert_eq!(
        quit.iter()
            .filter_map(toml::Value::as_str)
            .collect::<Vec<_>>(),
        ["q", "F8", "F9"]
    );
    page.handle(Down.into());
    page.handle(Down.into());
    page.handle(Insert.into());
    assert!(matches!(page.handle(F(7).into()), ResultState::Saved));
    assert!(matches!(page.handle(Delete.into()), ResultState::Saved));
    let stored = read();
    let global = &stored["keybindings"]["global"];
    assert!(global.get("refresh").is_none());
    assert_eq!(global["quit"].as_array().unwrap().len(), 3);
    let (g, f) = page.menu[page.category].rows[page.row];
    assert_eq!(page.editor.groups[g].fields[f].text, r#"["r", "F5"]"#);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn status_and_conflict_messages_use_current_locale() {
    use KeyCode::*;
    let path = std::env::temp_dir().join(format!("taskmgr-locale-{}.toml", std::process::id()));
    let mut page = SettingsPage::new(Editor::open(Some(&path)).unwrap());
    page.handle(Left.into());
    for (locale, expected) in [("en-US", "Global › Quit"), ("zh-CN", "全局 › 退出")] {
        crate::i18n::select(locale);
        let mut term = test_terminal(100, 14);
        term.draw(|frame| page.draw(frame, None)).unwrap();
        let text = term.backend().to_string();
        assert!(text.contains(expected));
        assert!(text.contains("Ins") && text.contains("Del"));
        for code in [Down, Insert, Char('q')] {
            page.handle(code.into());
        }
        assert!(page.error.as_deref().unwrap().contains(expected));
        page.handle(Esc.into());
        page.handle(Esc.into());
        page.handle(Home.into());
    }
}

#[test]
fn remapped_settings_actions_drive_hints_and_capture_preview() {
    use KeyCode::*;
    use ratatui::style::Color;
    crate::i18n::select("en-US");
    let path = std::env::temp_dir().join(format!("taskmgr-remap-{}.toml", std::process::id()));
    std::fs::write(&path, "[keybindings.settings]\nadd = 'F7'\nreset = 'F8'\n").unwrap();
    let config = crate::config::Settings::load(Some(&path), true);
    assert!(config.invalid.is_empty());
    config.keys.install();
    let mut page = SettingsPage::new(Editor::open(Some(&path)).unwrap());
    for code in [Left, Down, Down] {
        page.handle(code.into());
    }
    let mut term = test_terminal(100, 16);
    term.draw(|f| page.draw(f, None)).unwrap();
    let text = term.backend().to_string();
    assert!(text.contains("F7 Add") && text.contains("F8 Reset"));
    for code in [Enter, F(7)] {
        page.handle(code.into());
        term.draw(|f| page.draw(f, None)).unwrap();
        let preview: String = term
            .backend()
            .buffer()
            .content
            .iter()
            .filter(|cell| cell.fg == Color::Gray)
            .map(|cell| cell.symbol())
            .collect();
        assert!(preview.contains(r#"["r", "F5"]"#));
        assert!(term.backend().to_string().contains("Press a key"));
        page.handle(Esc.into());
        page.handle(Esc.into());
    }
    page.handle(F(7).into());
    assert!(matches!(page.handle(F(9).into()), ResultState::Saved));
    assert!(matches!(page.handle(F(8).into()), ResultState::Saved));
    std::fs::remove_file(path).unwrap();
}

#[test]
fn remapped_navigation_and_options_are_isolated_from_text_and_capture() {
    use KeyCode::*;
    crate::i18n::select("en-US");
    let path = std::env::temp_dir().join(format!("taskmgr-nav-{}.toml", std::process::id()));
    std::fs::write(
        &path,
        r#"
[keybindings.global]
next_tab = "F6"
[keybindings.settings]
prev_category = "h"
next_category = "l"
edit = "e"
back = "b"
prev_option = "h"
next_option = ["l", "Ctrl+n"]
"#,
    )
    .unwrap();
    let config = crate::config::Settings::load(Some(&path), true);
    assert!(config.invalid.is_empty(), "{:?}", config.invalid);
    config.keys.install();
    let mut page = SettingsPage::new(Editor::open(Some(&path)).unwrap());
    for code in [Char('e'), Char('l'), Char('b')] {
        page.handle(code.into());
    }
    assert!(matches!(&page.draft,Some(Draft::Text(text)) if text=="1slb"));
    page.handle(Esc.into());
    for code in [Char('l'), F(6), Char('l'), Char('l'), Down, Char('e')] {
        page.handle(code.into());
    }
    assert_eq!(page.menu[page.category].name, "ui");
    page.handle(Char('l').into());
    assert!(matches!(&page.draft,Some(Draft::Choice(text)) if text=="amber"));
    page.handle(Char('h').into());
    page.handle(KeyEvent::new(Char('n'), KeyModifiers::CONTROL));
    assert!(matches!(page.handle(Enter.into()), ResultState::Saved));
    assert_eq!(
        crate::config::Settings::load(Some(&path), true).theme,
        "amber"
    );
    for code in [Char('l'), Char('l')] {
        page.handle(code.into());
    }
    let mut term = test_terminal(120, 16);
    term.draw(|frame| page.draw(frame, None)).unwrap();
    let text = term.backend().to_string();
    for hint in ["h/l Category", "e Edit", "b Back", "e to rebind"] {
        assert!(text.contains(hint), "{hint}: {text}");
    }
    page.handle(Char('e').into());
    assert!(matches!(page.draft, Some(Draft::Capture(_))));
    page.handle(Esc.into());
    page.handle(Esc.into());
    assert!(matches!(page.handle(Char('b').into()), ResultState::Close));
    std::fs::remove_file(path).unwrap();
}

#[test]
fn confirm_escape_appends_to_an_independent_binding() {
    use KeyCode::*;
    let path = std::env::temp_dir().join(format!("taskmgr-esc-{}.toml", std::process::id()));
    let mut page = SettingsPage::new(Editor::open(Some(&path)).unwrap());
    page.handle(Left.into());
    page.row = page.menu[page.category]
        .rows
        .iter()
        .position(|&(g, f)| {
            let group = &page.editor.groups[g];
            group.name == "keybindings.performance" && group.fields[f].key == "left"
        })
        .unwrap();
    for code in [Insert, Esc, Char('q')] {
        page.handle(code.into());
    }
    assert!(!path.exists());
    assert!(matches!(page.handle(Enter.into()), ResultState::Saved));
    let saved = std::fs::read_to_string(&path)
        .unwrap()
        .parse::<toml::Table>()
        .unwrap();
    let keys = &saved["keybindings"]["performance"]["left"];
    assert_eq!(keys[0].as_str(), Some("Left"));
    assert_eq!(keys[1].as_str(), Some("Esc"));
    std::fs::remove_file(path).unwrap();
}

fn mouse_page(tag: &str) -> (std::path::PathBuf, SettingsPage, TestTerminal) {
    let path = std::env::temp_dir().join(format!("taskmgr-{tag}-{}.toml", std::process::id()));
    let mut page = SettingsPage::new(Editor::open(Some(&path)).unwrap());
    let mut term = test_terminal(100, 18);
    term.draw(|frame| page.draw(frame, None)).unwrap();
    (path, page, term)
}

#[test]
fn mouse_navigates_categories_and_ignores_section_borders_and_drafts() {
    use crate::ui::testing::mouse;
    use crossterm::event::{MouseButton::Left, MouseEventKind::*};
    let (path, mut page, mut term) = mouse_page("click");
    let index = page
        .menu
        .iter()
        .position(|c| c.name == "keybindings")
        .unwrap();
    assert!(page.mouse(mouse(Down(Left), 5, index as u16 + 2)));
    term.draw(|frame| page.draw(frame, None)).unwrap();
    assert_eq!(page.category, index);
    assert!(!page.mouse(mouse(Down(Left), 33, 2)));
    assert!(page.mouse(mouse(Down(Left), 33, 4)));
    assert_eq!(page.row, 1);
    assert!(matches!(page.draft, Some(Draft::Capture(_))));
    assert!(!page.mouse(mouse(ScrollDown, 33, 5)));
    term.draw(|frame| page.draw(frame, None)).unwrap();
    page.click(page.shortcuts.at(1, 17).unwrap());
    assert!(page.draft.is_none());
    assert!(page.mouse(mouse(ScrollDown, 33, 5)));
    term.draw(|frame| page.draw(frame, None)).unwrap();
    assert!(page.list.offset() > 0);
    page.handle(KeyCode::Enter.into());
    assert!(!page.mouse(mouse(Down(Left), 5, 2)));
    assert_eq!(page.category, index);
    assert!(!path.exists());
}

#[test]
fn click_choice_then_save_from_footer() {
    use crate::config::keys::Binding;
    use crate::ui::{Control, testing::mouse};
    use crossterm::event::{MouseButton::Left, MouseEventKind::Down};
    let (path, mut page, mut term) = mouse_page("choice");
    assert!(page.mouse(mouse(Down(Left), 5, 6)));
    term.draw(|frame| page.draw(frame, None)).unwrap();
    assert!(page.mouse(mouse(Down(Left), 34, 3)));
    assert!(matches!(page.draft, Some(Draft::Choice(_))));
    term.draw(|frame| page.draw(frame, None)).unwrap();
    assert_eq!(
        page.shortcuts.at(1, 17),
        Some(Control::Key(Binding::PrevOption))
    );
    assert_eq!(
        page.shortcuts.at(2, 17),
        Some(Control::Key(Binding::NextOption))
    );
    for arrow in ["›", "‹"] {
        let x = (30..100)
            .find(|&x| term.backend().buffer()[(x, 3)].symbol() == arrow)
            .unwrap();
        let control = page.shortcuts.at(x, 3).unwrap();
        assert_eq!(
            control,
            Control::Key(if arrow == "›" {
                Binding::NextOption
            } else {
                Binding::PrevOption
            })
        );
        page.click(control);
        term.draw(|frame| page.draw(frame, None)).unwrap();
    }
    page.click(page.shortcuts.at(2, 17).unwrap());
    assert!(!path.exists());
    let save = (0..100)
        .find_map(|x| page.shortcuts.at(x, 17).filter(|c| *c == Control::Accept))
        .unwrap();
    assert!(matches!(page.click(save), ResultState::Saved));
    assert_eq!(
        crate::config::Settings::load(Some(&path), true).theme,
        "amber"
    );
    std::fs::remove_file(path).unwrap();
}

#[test]
fn unknown_keys_prompt_and_can_be_kept_or_deleted() {
    use KeyCode::*;
    crate::i18n::select("zh-CN");
    let path = std::env::temp_dir().join(format!("taskmgr-unknown-{}.toml", std::process::id()));
    let original = "[ui]\ntheme = 'violet'\nghost = 1\n[plugin]\na = 1\n";
    std::fs::write(&path, original).unwrap();
    let mut page = SettingsPage::new(Editor::open(Some(&path)).unwrap());
    assert!(page.confirm_unknown);
    let mut term = test_terminal(100, 22);
    term.draw(|frame| page.draw(frame, None)).unwrap();
    let text = term.backend().to_string();
    assert!(text.contains("未识别的配置项"));
    assert!(text.contains("发现 2 个未识别的配置项"));
    assert!(text.contains("ghost") && text.contains("plugin"));
    // Editing is blocked until the prompt is answered.
    assert!(matches!(page.handle(Enter.into()), ResultState::Stay));
    assert!(matches!(page.handle(Esc.into()), ResultState::Stay));
    assert!(!page.confirm_unknown);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    // Reopening prompts again; accepting removes only unknown entries.
    let mut page = SettingsPage::new(Editor::open(Some(&path)).unwrap());
    assert!(page.confirm_unknown);
    assert!(matches!(page.handle(Char('y').into()), ResultState::Saved));
    assert!(!page.confirm_unknown);
    let saved = std::fs::read_to_string(&path).unwrap();
    let file = saved.parse::<toml::Table>().unwrap();
    assert!(file.get("plugin").is_none());
    assert!(file["ui"].get("ghost").is_none());
    assert_eq!(file["ui"]["theme"].as_str(), Some("violet"));
    // Mouse confirmation uses the same prompt actions.
    std::fs::write(&path, original).unwrap();
    let mut page = SettingsPage::new(Editor::open(Some(&path)).unwrap());
    assert!(matches!(
        page.click(crate::ui::Control::Accept),
        ResultState::Saved
    ));
    assert!(
        crate::config::Settings::load(Some(&path), true)
            .invalid
            .is_empty()
    );
    std::fs::remove_file(path).unwrap();
}
