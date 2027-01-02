use super::*;
use crate::ui::testing::{TestTerminal, test_terminal};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

enum ResultState {
    Stay,
    Close,
    Saved,
}

impl SettingsPage {
    fn render_test(&mut self, frame: &mut ratatui::Frame<'_>) {
        self.draw(frame, &crate::ui::PageCtx::test(&Default::default()));
    }

    fn select_field(&mut self, section: &str, key: &str) {
        self.row = self.menu[self.category]
            .rows
            .iter()
            .position(|&(g, f)| {
                let group = &self.editor.groups[g];
                group.name == section && group.fields[f].key == key
            })
            .unwrap();
    }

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
fn capture_enforces_conflicts_saves_aliases_and_localizes_messages() {
    let original_locale = crate::i18n::locale();
    crate::i18n::select("zh-CN");
    use KeyCode::*;
    use crossterm::event::KeyEventKind;
    let path = std::env::temp_dir().join(format!("taskmgr-capture-{}.toml", std::process::id()));
    let mut page = SettingsPage::new(Editor::open(Some(&path)).unwrap());
    page.handle(Left.into());
    page.select_field("keybindings.global", "refresh");
    page.handle(Enter.into());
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
    std::fs::remove_file(&path).unwrap();

    let path =
        std::env::temp_dir().join(format!("taskmgr-capture-local-{}.toml", std::process::id()));
    let original = "[keybindings.global]\nquit = 'z'\n";
    std::fs::write(&path, original).unwrap();
    let mut page = SettingsPage::new(Editor::open(Some(&path)).unwrap());
    page.handle(Left.into());
    page.select_field("keybindings.processes", "tree");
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
    page.select_field("keybindings.startup", "toggle");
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
    std::fs::remove_file(&path).unwrap();

    let path = std::env::temp_dir().join(format!("taskmgr-locale-{}.toml", std::process::id()));
    let mut page = SettingsPage::new(Editor::open(Some(&path)).unwrap());
    page.handle(Left.into());
    page.select_field("keybindings.global", "quit");
    for (locale, expected) in [("en-US", "Global › Quit"), ("zh-CN", "全局 › 退出")] {
        crate::i18n::select(locale);
        let mut term = test_terminal(100, 14);
        term.draw(|frame| page.render_test(frame)).unwrap();
        let text = term.backend().to_string();
        assert!(text.contains(expected));
        assert!(text.contains("Ins") && text.contains("Del"));
        for code in [Down, Insert, Char('q')] {
            page.handle(code.into());
        }
        assert!(page.error.as_deref().unwrap().contains(expected));
        page.handle(Esc.into());
        page.handle(Esc.into());
        page.select_field("keybindings.global", "quit");
    }
    crate::i18n::select(original_locale);
}

#[test]
fn insert_delete_and_escape_append_overrides() {
    crate::i18n::select("zh-CN");
    use KeyCode::*;
    let path = std::env::temp_dir().join(format!("taskmgr-append-{}.toml", std::process::id()));
    let mut page = SettingsPage::new(Editor::open(Some(&path)).unwrap());
    page.handle(Left.into());
    page.select_field("keybindings.global", "quit");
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
    page.handle(Insert.into());
    assert!(matches!(page.handle(F(7).into()), ResultState::Saved));
    assert!(matches!(page.handle(Delete.into()), ResultState::Saved));
    let stored = read();
    let global = &stored["keybindings"]["global"];
    assert!(global.get("refresh").is_none());
    assert_eq!(global["quit"].as_array().unwrap().len(), 3);
    let (g, f) = page.menu[page.category].rows[page.row];
    assert_eq!(page.editor.groups[g].fields[f].text, r#"["r", "F5"]"#);
    std::fs::remove_file(&path).unwrap();

    let path = std::env::temp_dir().join(format!("taskmgr-esc-{}.toml", std::process::id()));
    let mut page = SettingsPage::new(Editor::open(Some(&path)).unwrap());
    page.handle(Left.into());
    page.select_field("keybindings.performance", "left");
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
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn remapped_settings_actions_and_navigation_are_isolated() {
    use KeyCode::*;
    use ratatui::style::Color;
    crate::i18n::select("en-US");
    let path = std::env::temp_dir().join(format!("taskmgr-remap-{}.toml", std::process::id()));
    std::fs::write(&path, "[keybindings.settings]\nadd = 'F7'\nreset = 'F8'\n").unwrap();
    let config = crate::config::Settings::load(Some(&path), true);
    assert!(config.invalid.is_empty());
    config.keys.install();
    let mut page = SettingsPage::new(Editor::open(Some(&path)).unwrap());
    page.handle(Left.into());
    page.select_field("keybindings.global", "refresh");
    let mut term = test_terminal(100, 16);
    term.draw(|f| page.render_test(f)).unwrap();
    let text = term.backend().to_string();
    assert!(text.contains("F7 Add") && text.contains("F8 Reset"));
    for code in [Enter, F(7)] {
        page.handle(code.into());
        term.draw(|f| page.render_test(f)).unwrap();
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
    std::fs::remove_file(&path).unwrap();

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
    for code in [Char('h'), Char('e'), Char('l'), Char('b')] {
        page.handle(code.into());
    }
    assert!(matches!(&page.draft,Some(Draft::Text(text)) if text.text()=="1slb"));
    for code in [Home, Right, Delete, Char('中'), End, Left, Backspace] {
        page.handle(code.into());
    }
    assert!(matches!(&page.draft, Some(Draft::Text(input)) if input.text() == "1中b"));
    page.handle(Esc.into());
    for code in [Char('l'), Down, Char('e')] {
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
    page.handle(Char('h').into());
    page.select_field("keybindings.global", "quit");
    let mut term = test_terminal(120, 16);
    term.draw(|frame| page.render_test(frame)).unwrap();
    let text = term.backend().to_string();
    for hint in ["h/l Category", "e Edit", "b Back", "e to rebind"] {
        assert!(text.contains(hint), "{hint}: {text}");
    }
    page.handle(Char('e').into());
    assert!(matches!(page.draft, Some(Draft::Capture(_))));
    page.handle(Esc.into());
    page.handle(Esc.into());
    assert!(matches!(page.handle(Char('b').into()), ResultState::Close));
    std::fs::remove_file(&path).unwrap();
    crate::config::keys::Keys::parse(None, &mut vec![]).install();
}

fn mouse_page(tag: &str) -> (std::path::PathBuf, SettingsPage, TestTerminal) {
    let path = std::env::temp_dir().join(format!("taskmgr-{tag}-{}.toml", std::process::id()));
    let mut page = SettingsPage::new(Editor::open(Some(&path)).unwrap());
    let mut term = test_terminal(100, 18);
    term.draw(|frame| page.render_test(frame)).unwrap();
    (path, page, term)
}

#[test]
fn compact_settings_keep_the_heading_and_selected_field_visible() {
    crate::i18n::select("zh-CN");
    let (_, mut page, _) = mouse_page("compact-settings");
    let mut term = test_terminal(36, 6);
    page.handle(KeyCode::Left.into());
    term.draw(|frame| page.render_test(frame)).unwrap();
    let text = term.backend().to_string();
    assert!(text.contains("采样周期") && !text.contains('┌'));
    assert_eq!(page.field_lines[1], 2);
    assert!(page.body_at(2, 2).is_none());
    page.select_field("logging", "retain_days");
    term.draw(|frame| page.render_test(frame)).unwrap();
    let text = term.backend().to_string();
    assert!(text.contains("高级设置") && !text.contains("高级设置 ›"));
    assert!(text.contains("▎ 日志保留天数"), "{text}");
    assert!(page.body_at(2, 1).is_none());
}

#[test]
fn wide_advanced_sections_have_separate_borders() {
    crate::i18n::select("zh-CN");
    let (_, mut page, _) = mouse_page("wide-settings");
    let mut term = test_terminal(100, 32);
    page.handle(KeyCode::Left.into());
    term.draw(|frame| page.render_test(frame)).unwrap();
    let text = term.backend().to_string();
    assert!(text.contains("[采样周期]") && text.contains("[日志]"));
    let bottom = text.lines().position(|line| line.contains('└')).unwrap() as u16;
    assert!(page.body_at(48, bottom).is_none());
    assert!(page.body_at(48, bottom + 1).is_none());
    assert!(page.body_at(48, bottom + 2).is_some());
    let rows = page.field_area;
    for x in [rows.x - 1, rows.right()] {
        assert!(page.body_at(x, bottom + 2).is_none());
    }
}

#[test]
fn mouse_navigates_categories_choices_and_saves() {
    use crate::ui::{Control, testing::mouse};
    use crossterm::event::{MouseButton::Left, MouseEventKind::*};
    let (path, mut page, mut term) = mouse_page("click");
    let index = page.menu.iter().position(|c| c.name == "advanced").unwrap();
    assert!(page.mouse(mouse(Down(Left), 20, index as u16 + 4)));
    term.draw(|frame| page.render_test(frame)).unwrap();
    assert!(!page.mouse(mouse(Down(Left), 48, 4)));
    assert!(page.mouse(mouse(Down(Left), 48, 6)));
    assert!(matches!(page.draft, Some(Draft::Text(_))));
    page.handle(KeyCode::Esc.into());
    page.select_field("keybindings.global", "refresh");
    term.draw(|frame| page.render_test(frame)).unwrap();
    let y = 4 + (page.field_lines[page.row] - page.list.offset()) as u16;
    assert!(page.mouse(mouse(Down(Left), 48, y)));
    assert!(matches!(page.draft, Some(Draft::Capture(_))));
    assert!(!page.mouse(mouse(ScrollDown, 48, 5)));
    term.draw(|frame| page.render_test(frame)).unwrap();
    page.click(page.shortcuts.at(16, 17).unwrap());
    assert!(page.draft.is_none());
    assert!(page.mouse(mouse(ScrollDown, 48, 5)));
    term.draw(|frame| page.render_test(frame)).unwrap();
    assert!(page.list.offset() > 0);
    page.handle(KeyCode::Enter.into());
    assert!(!page.mouse(mouse(Down(Left), 20, 4)));
    assert_eq!(page.category, index);
    assert!(!path.exists());

    let (path, mut page, mut term) = mouse_page("choice");
    assert!(page.mouse(mouse(Down(Left), 20, 4)));
    term.draw(|frame| page.render_test(frame)).unwrap();
    assert!(page.mouse(mouse(Down(Left), 49, 5)));
    term.draw(|frame| page.render_test(frame)).unwrap();
    let next = (45..100)
        .find(|&x| term.backend().buffer()[(x, 5)].symbol() == "›")
        .unwrap();
    page.click(page.shortcuts.at(next, 5).unwrap());
    term.draw(|frame| page.render_test(frame)).unwrap();
    assert!(!path.exists());
    let save = (0..100)
        .find_map(|x| page.shortcuts.at(x, 17).filter(|c| *c == Control::Accept))
        .unwrap();
    assert!(matches!(page.click(save), ResultState::Saved));
    assert_eq!(
        crate::config::Settings::load(Some(&path), true).theme,
        "amber"
    );
    std::fs::remove_file(&path).unwrap();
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
    term.draw(|frame| page.render_test(frame)).unwrap();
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

#[test]
fn advanced_groups_save_and_reload_without_shortcut_controls_on_logging() {
    use crate::config::Settings;
    use KeyCode::*;
    let path = std::env::temp_dir().join(format!("taskmgr-advanced-{}.toml", std::process::id()));
    let initial = Settings::load(Some(&path), false);
    let mut page = SettingsPage::new(Editor::open(Some(&path)).unwrap());
    crate::i18n::select("zh-CN");
    page.handle(Left.into());
    assert_eq!(page.menu[page.category].name, "advanced");
    page.select_field("logging", "level");
    let mut term = test_terminal(100, 24);
    term.draw(|frame| page.render_test(frame)).unwrap();
    let text = term.backend().to_string();
    assert!(text.contains(crate::i18n::tr("settings.groups.advanced")));
    assert!(!text.contains("Ins") && !text.contains("Del"));
    for code in [Insert, Delete] {
        assert!(matches!(page.handle(code.into()), ResultState::Stay));
        assert!(page.draft.is_none());
    }
    for code in [Enter, Right, Enter] {
        page.handle(code.into());
    }
    page.select_field("intervals", "background_multiplier");
    for code in [Enter, Backspace, Char('4'), Enter] {
        page.handle(code.into());
    }
    page.select_field("logging", "retain_days");
    for code in [Enter, Backspace, Char('3'), Enter] {
        page.handle(code.into());
    }
    let saved = initial.reload(Some(&path)).unwrap();
    assert!(saved.invalid.is_empty());
    assert_eq!(saved.level, "debug");
    assert_eq!(saved.retain_days, 3);
    assert_eq!(saved.background_multiplier, 4);

    let mut compact = test_terminal(80, 8);
    compact.draw(|frame| page.render_test(frame)).unwrap();
    assert!(
        compact
            .backend()
            .to_string()
            .contains("日志 › 日志保留天数")
    );
    std::fs::remove_file(path).unwrap();
}

#[test]
fn outside_click_submits_text_and_choice_fields_and_preserves_invalid_drafts() {
    use crate::{
        collect::Snapshot,
        config::keys::Binding,
        ui::{Control, PageCtx, Pages, testing::mouse},
    };
    use crossterm::event::{MouseButton::Left, MouseEventKind::Down};
    let path = std::env::temp_dir().join(format!("taskmgr-blur-{}.toml", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut pages = Pages::default();
    let mut page = SettingsPage::new(Editor::open(Some(&path)).unwrap());
    page.handle(KeyCode::Left.into());
    page.select_field("intervals", "system");
    page.handle(KeyCode::Enter.into());
    page.handle(KeyCode::Char('x').into());
    pages.settings = Some(page);
    let mut term = test_terminal(100, 24);
    let snapshot = Snapshot::default();
    let ctx = PageCtx::test(&snapshot);
    pages.show(&mut term, &ctx);
    let area = pages.settings.as_ref().unwrap().shortcuts.editor_area;
    let outside = mouse(Down(Left), 0, 0);
    assert_eq!(pages.shortcut(mouse(Down(Left), area.x, area.y)), None);
    let control = pages.shortcut(outside).unwrap();
    assert_eq!(control, Control::Accept);
    let page = pages.settings.as_mut().unwrap();
    assert!(matches!(page.click(control), ResultState::Stay));
    assert!(page.error.is_some());
    assert!(matches!(&page.draft, Some(Draft::Text(input)) if input.text().ends_with('x')));
    assert!(!path.exists());
    page.handle(KeyCode::Esc.into());
    page.handle(KeyCode::Right.into());
    page.select_field("ui", "theme");
    page.handle(KeyCode::Enter.into());
    assert!(matches!(page.draft, Some(Draft::Choice(_))));
    pages.show(&mut term, &ctx);
    let area = pages.settings.as_ref().unwrap().shortcuts.editor_area;
    assert_eq!(
        pages.shortcut(mouse(Down(Left), area.x, area.y)),
        Some(Control::Key(Binding::PrevOption))
    );
    assert_eq!(pages.shortcut(mouse(Down(Left), area.x + 2, area.y)), None);
    let next = (area.x..area.right())
        .find(|&x| term.backend().buffer()[(x, area.y)].symbol() == "›")
        .unwrap();
    let next_control = pages.shortcut(mouse(Down(Left), next, area.y)).unwrap();
    assert_eq!(next_control, Control::Key(Binding::NextOption));
    let page = pages.settings.as_mut().unwrap();
    assert!(matches!(page.click(next_control), ResultState::Stay));
    pages.show(&mut term, &ctx);
    let control = pages.shortcut(outside).unwrap();
    assert_eq!(control, Control::Accept);
    let page = pages.settings.as_mut().unwrap();
    assert!(matches!(page.click(control), ResultState::Saved));
    assert!(page.draft.is_none());
    assert_eq!(
        crate::config::Settings::load(Some(&path), true).theme,
        "amber"
    );
    // Shortcut capture does not submit on outside click.
    page.handle(KeyCode::Left.into());
    page.select_field("keybindings.global", "refresh");
    page.handle(KeyCode::Enter.into());
    assert!(matches!(page.draft, Some(Draft::Capture(_))));
    pages.show(&mut term, &ctx);
    assert_eq!(pages.shortcut(outside), None);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn settings_history_clear_uses_binding_and_clicks_align_below_summary() {
    use crate::{
        collect::Snapshot,
        config::keys::Binding,
        history::{HistoryStatus, WriterMode},
        ui::{PageCtx, testing::mouse},
    };
    use crossterm::event::{MouseButton::Left, MouseEventKind::Down};
    let path = std::env::temp_dir().join(format!(
        "taskmgr-settings-history-{}.toml",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    let mut page = SettingsPage::new(Editor::open(Some(&path)).unwrap());
    let hist_idx = page
        .menu
        .iter()
        .position(|c| c.name == "history")
        .expect("history settings category");
    page.category = hist_idx;
    page.history_status = Some(HistoryStatus {
        enabled: true,
        mode: WriterMode::Writing,
        ..HistoryStatus::default()
    });

    let empty = Snapshot::default();
    let ctx = PageCtx::test(&empty);
    let mut term = test_terminal(100, 24);
    term.draw(|frame| page.draw(frame, &ctx)).unwrap();

    // Clicking the 2nd visible row in field_area must select row index 1 (not off by 3!).
    let click = mouse(Down(Left), page.field_area.x + 2, page.field_area.y + 1);
    assert!(page.mouse(click));
    assert_eq!(page.row, 1);

    // Cancel draft opened by click, then test ClearHistory binding in readonly vs writable.
    page.input(KeyCode::Esc.into(), None);
    page.readonly = true;
    page.input(KeyCode::Char('c').into(), Some(Binding::ClearHistory));
    assert!(page.error.is_some());

    page.readonly = false;
    page.input(KeyCode::Char('c').into(), Some(Binding::ClearHistory));
    assert!(page.confirm_clear_history);
    // Confirming with 'y' emits Outcome::ClearHistory.
    let outcome = page.input(KeyCode::Char('y').into(), None);
    assert!(matches!(outcome, Outcome::ClearHistory));

    // Performance live-chart fields (`points`, `window`) are separated from Auto History.
    let perf_idx = page
        .menu
        .iter()
        .position(|c| c.name == "performance")
        .expect("performance settings category");
    assert_ne!(perf_idx, hist_idx);
    let perf_keys: Vec<&str> = page.menu[perf_idx]
        .rows
        .iter()
        .map(|&(g, f)| page.editor.groups[g].fields[f].key.as_str())
        .collect();
    assert_eq!(perf_keys, vec!["points", "window"]);
    let hist_keys: Vec<&str> = page.menu[hist_idx]
        .rows
        .iter()
        .map(|&(g, f)| page.editor.groups[g].fields[f].key.as_str())
        .collect();
    assert!(!hist_keys.contains(&"points"));
    assert!(!hist_keys.contains(&"window"));
    assert!(hist_keys.contains(&"enabled"));

    let _ = std::fs::remove_file(&path);
}
