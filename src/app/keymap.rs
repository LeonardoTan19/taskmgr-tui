use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::ui::PageAction;

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Quit,
    Refresh,
    SwitchTab,
    Navigate(PageAction),
    Terminate,
    Confirm,
    Cancel,
}

pub fn map(key: KeyEvent, confirming: bool) -> Option<Action> {
    use KeyCode::*;
    if key.kind == KeyEventKind::Release {
        return None;
    }
    if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, Char('c' | 'C')) {
        return Some(Action::Quit);
    }
    if !(key.modifiers - KeyModifiers::SHIFT).is_empty() {
        return None;
    }
    let press = key.kind == KeyEventKind::Press;
    if confirming {
        return match key.code {
            Char('y' | 'Y') if press => Some(Action::Confirm),
            Char('n' | 'N') | Esc => Some(Action::Cancel),
            _ => None,
        };
    }
    Some(match key.code {
        Tab | BackTab => Action::SwitchTab,
        Char('q') => Action::Quit,
        Char('r') | F(5) => Action::Refresh,
        Delete | Char('x') if press => Action::Terminate,
        Up | Char('k') => Action::Navigate(PageAction::Up),
        Down | Char('j') => Action::Navigate(PageAction::Down),
        PageUp => Action::Navigate(PageAction::PageUp),
        PageDown => Action::Navigate(PageAction::PageDown),
        Home => Action::Navigate(PageAction::Home),
        End => Action::Navigate(PageAction::End),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modal_consumes_shortcuts_but_never_ctrl_c() {
        let key = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
        assert_eq!(map(key('q'), true), None);
        assert_eq!(map(key('j'), true), None);
        let tab = KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE);
        assert_eq!(map(tab, true), None);
        assert_eq!(map(tab, false), Some(Action::SwitchTab));
        assert_eq!(map(key('y'), false), None);
        assert_eq!(map(key('y'), true), Some(Action::Confirm));
        assert_eq!(map(key('n'), true), Some(Action::Cancel));
        let mut emergency = key('c');
        emergency.modifiers = KeyModifiers::CONTROL;
        assert_eq!(map(emergency, true), Some(Action::Quit));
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
