use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::{
    config::keys::{self, Binding, Chord},
    ui::{
        FilterAction, InputLayer, PageAction, Pages, PerformanceAction, ProcessAction, Route, Tab,
    },
};

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Help,
    HelpMove(PageAction),
    Quit,
    Record { process: bool },
    Language,
    Settings,
    SettingsKey(KeyEvent, Option<Binding>),
    SettingsClick(crate::ui::Control),
    Click(PageAction),
    Reload,
    Refresh,
    Route(Route),
    Navigate(PageAction),
    Confirm,
    Cancel,
}

pub fn map(key: KeyEvent, confirming: bool, pages: &Pages) -> Option<Action> {
    if key.kind == KeyEventKind::Release {
        return None;
    }
    let chord = Chord::event(key);
    if chord.emergency() {
        return Some(Action::Quit);
    }
    let press = key.kind == KeyEventKind::Press;
    let binding = || keys::resolve(chord, pages.focus());
    match pages.input_layer(confirming) {
        InputLayer::Settings(focus) => {
            let binding = focus.and_then(|focus| keys::resolve(chord, focus));
            return Some(Action::SettingsKey(key, binding));
        }
        InputLayer::Filter => {
            if !(key.modifiers - KeyModifiers::SHIFT).is_empty() {
                return None;
            }
            let edit = match key.code {
                KeyCode::Char(c) if !c.is_control() => FilterAction::Input(c),
                KeyCode::Backspace => FilterAction::Erase,
                KeyCode::Enter => FilterAction::Apply,
                KeyCode::Esc => FilterAction::Cancel,
                _ => return None,
            };
            return Some(Action::Navigate(PageAction::Filter(edit)));
        }
        InputLayer::Confirmation => {
            if !press {
                return None;
            }
            if (key.modifiers - KeyModifiers::SHIFT).is_empty() {
                match key.code {
                    KeyCode::Char('y' | 'Y') => return Some(Action::Confirm),
                    KeyCode::Char('n' | 'N') | KeyCode::Esc => return Some(Action::Cancel),
                    _ => {}
                }
            }
            return (binding() == Some(Binding::Reload)).then_some(Action::Reload);
        }
        InputLayer::Help(selected) => {
            if !press
                && !matches!(
                    key.code,
                    KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown
                )
            {
                return None;
            }
            return Some(match key.code {
                KeyCode::Esc => Action::Help,
                KeyCode::Enter => return click(selected?, false, pages),
                KeyCode::Up => Action::HelpMove(PageAction::Up),
                KeyCode::Down => Action::HelpMove(PageAction::Down),
                KeyCode::PageUp => Action::HelpMove(PageAction::PageUp),
                KeyCode::PageDown => Action::HelpMove(PageAction::PageDown),
                KeyCode::Home => Action::HelpMove(PageAction::Home),
                KeyCode::End => Action::HelpMove(PageAction::End),
                _ if binding() == Some(Binding::Help) => Action::Help,
                _ => return None,
            });
        }
        InputLayer::Page => {}
    }
    let binding = binding()?;
    if !press && !binding.repeatable() {
        return None;
    }
    action_for(binding, pages)
}

pub fn click(control: crate::ui::Control, confirming: bool, pages: &Pages) -> Option<Action> {
    use crate::ui::Control::*;
    match pages.input_layer(confirming) {
        InputLayer::Confirmation => {
            return match control {
                Accept if pages.confirm_visible() => Some(Action::Confirm),
                Cancel => Some(Action::Cancel),
                _ => None,
            };
        }
        InputLayer::Settings(_) => return Some(Action::SettingsClick(control)),
        InputLayer::Filter => {
            return Some(Action::Navigate(PageAction::Filter(match control {
                Accept => FilterAction::Apply,
                Cancel => FilterAction::Cancel,
                Key(_) => return None,
            })));
        }
        InputLayer::Help(_) | InputLayer::Page => {}
    }
    let Key(binding) = control else { return None };
    match action_for(binding, pages)? {
        Action::Navigate(action) => Some(Action::Click(action)),
        other => Some(other),
    }
}

fn action_for(binding: Binding, pages: &Pages) -> Option<Action> {
    use Binding::*;
    use PageAction::{Performance, Processes};
    Some(match binding {
        Help => Action::Help,
        Quit => Action::Quit,
        Record | RecordProcess => Action::Record {
            process: binding == RecordProcess,
        },
        Refresh => Action::Refresh,
        Reload => Action::Reload,
        Language => Action::Language,
        Settings => Action::Settings,
        NextTab => Action::Route(Route::Next),
        PrevTab => Action::Route(Route::Previous),
        HistoryBack => Action::Route(Route::Back),
        HistoryForward => Action::Route(Route::Forward),
        Up => Action::Navigate(PageAction::Up),
        Down => Action::Navigate(PageAction::Down),
        PageUp => Action::Navigate(PageAction::PageUp),
        PageDown => Action::Navigate(PageAction::PageDown),
        Home => Action::Navigate(PageAction::Home),
        End => Action::Navigate(PageAction::End),
        Filter => Action::Navigate(PageAction::Filter(FilterAction::Begin)),
        Clear if pages.focus() == keys::Focus::Header => Action::Navigate(PageAction::Header),
        Clear if pages.active == Tab::Processes => {
            Action::Navigate(Processes(ProcessAction::Clear))
        }
        Clear => Action::Navigate(PageAction::Filter(FilterAction::Clear)),
        Tree => Action::Navigate(Processes(ProcessAction::Tree)),
        Header => Action::Navigate(PageAction::Header),
        Descendants => Action::Navigate(Processes(ProcessAction::Descendants)),
        Kill => Action::Navigate(Processes(ProcessAction::Kill)),
        KillTree => Action::Navigate(Processes(ProcessAction::KillTree)),
        ShowOwner | ShowNetwork => Action::Navigate(PageAction::Related),
        Inspect => Action::Navigate(Processes(ProcessAction::Inspect)),
        Reveal => Action::Navigate(Processes(ProcessAction::Reveal)),
        CopyField => Action::Navigate(Processes(ProcessAction::Copy)),
        SectionLeft => Action::Navigate(Processes(ProcessAction::Left)),
        SectionRight => Action::Navigate(Processes(ProcessAction::Right)),
        Detail => Action::Navigate(Processes(ProcessAction::Detail)),
        Fold => Action::Navigate(Processes(ProcessAction::Fold)),
        FoldAll => Action::Navigate(Processes(ProcessAction::FoldAll)),
        ColumnLeft => Action::Navigate(PageAction::ColumnLeft),
        ColumnRight => Action::Navigate(PageAction::ColumnRight),
        Sort => Action::Navigate(PageAction::Sort),
        Left => Action::Navigate(Performance(PerformanceAction::Left)),
        Right => Action::Navigate(Performance(PerformanceAction::Right)),
        Toggle => Action::Navigate(Performance(PerformanceAction::Toggle)),
        StartupDetail => Action::Navigate(PageAction::StartupDetail),
        Service | Startup => Action::Navigate(PageAction::Toggle),
        PrevCategory | NextCategory | EditSetting | BackSetting | PrevOption | NextOption
        | AddShortcut | ResetShortcut => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn map(key: KeyEvent, confirming: bool) -> Option<Action> {
        super::map(key, confirming, &Pages::default())
    }

    #[test]
    fn table_focus_routes_space_to_sort_and_escape_back_to_the_list() {
        use crate::{collect::Snapshot, ui::PageCtx};
        use ratatui::{Terminal, backend::TestBackend};
        let ctx = PageCtx {
            snapshot: &Snapshot::default(),
            readonly: false,
            recording: None,
            message: None,
            confirm: None,
            termination: "",
        };
        let mut pages = Pages::default();
        let mut term = Terminal::new(TestBackend::new(90, 12)).unwrap();
        for tab in [
            Tab::Services,
            Tab::Startup,
            Tab::Sessions,
            Tab::Network,
            Tab::Processes,
        ] {
            pages.switch_to(tab);
            term.draw(|frame| pages.draw(frame, &ctx)).unwrap();
            for (code, expected) in [
                (KeyCode::Char('s'), PageAction::Header),
                (KeyCode::Right, PageAction::ColumnRight),
                (KeyCode::Char(' '), PageAction::Sort),
                (KeyCode::Esc, PageAction::Header),
            ] {
                assert_eq!(
                    super::map(code.into(), false, &pages),
                    Some(Action::Navigate(expected)),
                    "{tab:?}"
                );
                assert!(pages.handle(expected, &ctx).is_none());
            }
            assert_ne!(pages.focus(), keys::Focus::Header);
        }
    }

    #[test]
    fn modal_consumes_shortcuts_but_never_ctrl_c() {
        let key = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
        assert_eq!(map(key('q'), true), None);
        assert_eq!(map(key('j'), true), None);
        let tab = KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE);
        assert_eq!(map(tab, true), None);
        assert_eq!(map(tab, false), Some(Action::Route(Route::Next)));
        assert_eq!(map(key('y'), false), None);
        assert_eq!(map(key('y'), true), Some(Action::Confirm));
        assert_eq!(map(key('n'), true), Some(Action::Cancel));
        let mut emergency = key('c');
        emergency.modifiers = KeyModifiers::CONTROL;
        assert_eq!(map(emergency, true), Some(Action::Quit));
    }

    #[test]
    fn ctrl_arrows_page_lists_on_press_and_repeat() {
        for (code, action) in [
            (KeyCode::Up, PageAction::PageUp),
            (KeyCode::Down, PageAction::PageDown),
        ] {
            for kind in [KeyEventKind::Press, KeyEventKind::Repeat] {
                let key = KeyEvent::new_with_kind(code, KeyModifiers::CONTROL, kind);
                assert_eq!(map(key, false), Some(Action::Navigate(action)));
            }
        }
    }

    #[test]
    fn ctrl_space_toggles_all_folds() {
        let key = KeyEvent::new(KeyCode::Char(' '), KeyModifiers::CONTROL);
        assert_eq!(
            map(key, false),
            Some(Action::Navigate(PageAction::Processes(
                ProcessAction::FoldAll
            )))
        );
    }

    #[test]
    fn never_confirm_or_terminate_on_repeat_or_release() {
        for kind in [KeyEventKind::Repeat, KeyEventKind::Release] {
            for (code, modal) in [('x', false), ('y', true)] {
                let key = KeyEvent::new_with_kind(KeyCode::Char(code), KeyModifiers::NONE, kind);
                assert_eq!(map(key, modal), None);
            }
        }
    }
}
