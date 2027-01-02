use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::{
    config::keys::{self, Binding, Chord},
    core::Domain,
    ui::{
        FilterAction, HistoryAction, InputLayer, PageAction, Pages, PerformanceAction,
        ProcessAction, Route, Tab,
    },
};

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Help,
    HelpMove(PageAction),
    Quit,
    Select(Tab),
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
            if focus == Some(keys::Focus::Settings)
                && let Some(tab @ (Binding::NextTab | Binding::PrevTab)) = binding
            {
                return press.then(|| action_for(tab, pages)).flatten();
            }
            return Some(Action::SettingsKey(key, binding));
        }
        InputLayer::Filter => {
            let plain = (key.modifiers - KeyModifiers::SHIFT).is_empty();
            let edit = match key.code {
                KeyCode::Tab if key.modifiers.is_empty() => FilterAction::Complete,
                KeyCode::Up if plain => FilterAction::PreviousSuggestion,
                KeyCode::Down if plain => FilterAction::NextSuggestion,
                KeyCode::Enter if plain => FilterAction::Apply,
                KeyCode::Esc if plain => FilterAction::Cancel,
                _ => FilterAction::Edit(crate::ui::TextEdit::from_key(key)?),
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
    use InputLayer::*;
    Some(match (pages.input_layer(confirming), control) {
        (Confirmation, Accept) if pages.confirm_visible() => Action::Confirm,
        (Confirmation, Cancel) => Action::Cancel,
        (Filter, Suggestion(index)) => {
            Action::Navigate(PageAction::Filter(FilterAction::PickSuggestion(index)))
        }
        (Filter, Accept) => Action::Navigate(PageAction::Filter(FilterAction::Apply)),
        (Filter, Cancel) => Action::Navigate(PageAction::Filter(FilterAction::Cancel)),
        (Page | Settings(Some(keys::Focus::Settings)), Select(tab)) => Action::Select(tab),
        (Settings(_), control) => Action::SettingsClick(control),
        (Help(_) | Page, Key(binding)) => match action_for(binding, pages)? {
            Action::Navigate(action) => Action::Click(action),
            other => other,
        },
        _ => return None,
    })
}

fn action_for(binding: Binding, pages: &Pages) -> Option<Action> {
    use Binding::*;
    use PageAction::{Performance, Processes};
    Some(match binding {
        Help => Action::Help,
        Quit => Action::Quit,
        Refresh => Action::Refresh,
        Reload => Action::Reload,
        Settings => Action::Select(Tab::Settings),
        ToggleSystem => Action::Route(Route::ToggleSystem),
        NextTab | PrevTab => Action::Select(pages.tab().adjacent(binding == PrevTab)),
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
        Clear if pages.active == Domain::History => {
            if !pages.history.filter.is_empty() {
                Action::Navigate(PageAction::Filter(FilterAction::Clear))
            } else if pages.history.has_range() {
                Action::Navigate(PageAction::History(HistoryAction::ClearRange))
            } else if !pages.history.follow {
                Action::Navigate(PageAction::History(HistoryAction::FollowLatest))
            } else {
                return None;
            }
        }
        Clear if pages.active == Domain::Processes => {
            Action::Navigate(Processes(ProcessAction::Clear))
        }
        Clear => Action::Navigate(PageAction::Filter(FilterAction::Clear)),
        HistoryLeft => Action::Navigate(PageAction::History(HistoryAction::CursorLeft)),
        HistoryRight => Action::Navigate(PageAction::History(HistoryAction::CursorRight)),
        HistoryPageLeft => Action::Navigate(PageAction::History(HistoryAction::PageLeft)),
        HistoryPageRight => Action::Navigate(PageAction::History(HistoryAction::PageRight)),
        HistoryZoomIn => Action::Navigate(PageAction::History(HistoryAction::ZoomIn)),
        HistoryZoomOut => Action::Navigate(PageAction::History(HistoryAction::ZoomOut)),
        HistoryZoomSelection => Action::Navigate(PageAction::History(HistoryAction::ZoomSelection)),
        HistoryRangeStart => Action::Navigate(PageAction::History(HistoryAction::RangeStart)),
        HistoryRangeEnd => Action::Navigate(PageAction::History(HistoryAction::RangeEnd)),
        HistoryMetric => Action::Navigate(PageAction::History(HistoryAction::NextMetric)),
        HistoryPrevMetric => Action::Navigate(PageAction::History(HistoryAction::PrevMetric)),
        HistoryLatest => Action::Navigate(PageAction::History(HistoryAction::FollowLatest)),
        HistoryInspect => Action::Navigate(PageAction::Related),
        HistoryGroup => Action::Navigate(PageAction::History(HistoryAction::ToggleGroup)),
        HistoryOverlay => Action::Navigate(PageAction::History(HistoryAction::ToggleOverlay)),
        Tree => Action::Navigate(Processes(ProcessAction::Tree)),
        Header => Action::Navigate(PageAction::Header),
        Descendants => Action::Navigate(Processes(ProcessAction::Descendants)),
        Kill => Action::Navigate(Processes(ProcessAction::Kill)),
        KillTree => Action::Navigate(Processes(ProcessAction::KillTree)),
        ShowChart | ShowOwner | ShowNetwork => Action::Navigate(PageAction::Related),
        Inspect => Action::Navigate(Processes(ProcessAction::Inspect)),
        Reveal => Action::Navigate(Processes(ProcessAction::Reveal)),
        CopyField | SystemCopy => Action::Navigate(PageAction::Copy),
        SectionPrevious => Action::Navigate(Processes(ProcessAction::SectionPrevious)),
        SectionNext => Action::Navigate(Processes(ProcessAction::SectionNext)),
        Fold => Action::Navigate(Processes(ProcessAction::Fold)),
        FoldAll => Action::Navigate(Processes(ProcessAction::FoldAll)),
        ColumnLeft => Action::Navigate(PageAction::ColumnLeft),
        ColumnRight => Action::Navigate(PageAction::ColumnRight),
        Sort => Action::Navigate(PageAction::Sort),
        Left => Action::Navigate(Performance(PerformanceAction::Left)),
        Right => Action::Navigate(Performance(PerformanceAction::Right)),
        CpuGrid => Action::Navigate(Performance(PerformanceAction::Grid)),
        Toggle => Action::Navigate(Performance(PerformanceAction::Toggle)),
        StartupDetail => Action::Navigate(PageAction::StartupDetail),
        ToggleUnknownConnections | SystemToggle | Service | Startup => {
            Action::Navigate(PageAction::Toggle)
        }
        PrevCategory | NextCategory | EditSetting | BackSetting | PrevOption | NextOption
        | AddShortcut | ResetShortcut | ClearHistory => return None,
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
        use crate::ui::testing::test_terminal;
        use crate::{collect::Snapshot, ui::PageCtx};
        let empty = Snapshot::default();
        let ctx = PageCtx::test(&empty);
        let mut pages = Pages::default();
        let mut term = test_terminal(90, 12);
        for tab in [
            Domain::Services,
            Domain::Startup,
            Domain::Network,
            Domain::Processes,
        ] {
            pages.switch_to(tab);
            pages.show(&mut term, &ctx);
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
    fn system_copy_uses_the_full_selected_value() {
        use crate::{
            collect::Snapshot,
            core::NetworkInfo,
            ui::{PageCtx, PageIntent, testing::test_terminal},
        };
        let name = "长网卡名".repeat(20);
        let mut snapshot = Snapshot::default();
        snapshot.networks.state = crate::collect::SampleState::Ready;
        snapshot.networks.data = Some(
            vec![NetworkInfo {
                id: "eth0".into(),
                name: name.clone(),
                ..Default::default()
            }]
            .into(),
        );
        let ctx = PageCtx::read_only(&snapshot);
        let mut pages = Pages::default();
        pages.switch_to(Domain::System);
        let mut term = test_terminal(48, 8);
        pages.show(&mut term, &ctx);
        pages.handle(PageAction::End, &ctx);
        pages.show(&mut term, &ctx);
        let Some(Action::Navigate(action)) = super::map(KeyCode::Char('c').into(), false, &pages)
        else {
            panic!("missing copy binding")
        };
        assert!(
            matches!(pages.handle(action, &ctx), Some(PageIntent::Copy(value)) if value == name)
        );
    }

    #[test]
    fn modal_consumes_shortcuts_but_never_ctrl_c() {
        let key = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
        assert_eq!(map(key('q'), true), None);
        assert_eq!(map(key('j'), true), None);
        let tab = KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE);
        assert_eq!(map(tab, true), None);
        assert_eq!(map(tab, false), Some(Action::Select(Tab::Performance)));
        assert_eq!(map(key('y'), false), None);
        assert_eq!(map(key('y'), true), Some(Action::Confirm));
        assert_eq!(map(key('n'), true), Some(Action::Cancel));
        let mut emergency = key('c');
        emergency.modifiers = KeyModifiers::CONTROL;
        assert_eq!(map(emergency, true), Some(Action::Quit));
    }

    #[test]
    fn paging_repeats_but_fold_kill_and_confirm_require_a_press() {
        use Action::{Confirm, Navigate};
        use KeyCode::{Char, Down, Up};
        use KeyEventKind::{Press, Release, Repeat};
        use PageAction::{PageDown, PageUp, Processes};
        use ProcessAction::{FoldAll, Kill};
        let ctrl = KeyModifiers::CONTROL;
        let plain = KeyModifiers::NONE;
        for (code, mods, modal, action, repeats) in [
            (Up, ctrl, false, Navigate(PageUp), true),
            (Down, ctrl, false, Navigate(PageDown), true),
            (Char(' '), ctrl, false, Navigate(Processes(FoldAll)), false),
            (Char('x'), plain, false, Navigate(Processes(Kill)), false),
            (Char('y'), plain, true, Confirm, false),
        ] {
            let event = |kind| map(KeyEvent::new_with_kind(code, mods, kind), modal);
            assert_eq!(event(Press).as_ref(), Some(&action), "{code:?}");
            assert_eq!(event(Repeat), repeats.then_some(action), "{code:?}");
            assert_eq!(event(Release), None, "{code:?}");
        }
    }

    #[test]
    fn history_keeps_global_tab_navigation_and_routes_dedicated_timeline_keys() {
        let mut pages = Pages::default();
        pages.switch_to(Domain::History);

        // Tab / Shift+Tab switch top-level tabs cleanly instead of trapping focus.
        assert_eq!(
            super::map(
                KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE),
                false,
                &pages
            ),
            Some(Action::Select(Tab::Settings))
        );
        assert_eq!(
            super::map(
                KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT),
                false,
                &pages
            ),
            Some(Action::Select(Tab::Network))
        );

        // Dedicated metric, fast cursor, and live follow keys route cleanly.
        assert_eq!(
            super::map(
                KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE),
                false,
                &pages
            ),
            Some(Action::Navigate(PageAction::History(
                HistoryAction::NextMetric
            )))
        );
        assert_eq!(
            super::map(
                KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT),
                false,
                &pages
            ),
            Some(Action::Navigate(PageAction::History(
                HistoryAction::PageLeft
            )))
        );
        assert_eq!(
            super::map(
                KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE),
                false,
                &pages
            ),
            Some(Action::Navigate(PageAction::History(
                HistoryAction::FollowLatest
            )))
        );

        // Esc in Follow mode is a no-op; clears range first, then exits cursor mode.
        let esc = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(super::map(esc, false, &pages), None);
        pages.history.follow = false;
        pages.history.cursor_ms = Some(10_000);
        pages.history.range_start_ms = Some(10_000);
        assert_eq!(
            super::map(esc, false, &pages),
            Some(Action::Navigate(PageAction::History(
                HistoryAction::ClearRange
            )))
        );
        pages.history.range_start_ms = None;
        assert_eq!(
            super::map(esc, false, &pages),
            Some(Action::Navigate(PageAction::History(
                HistoryAction::FollowLatest
            )))
        );
    }
}
