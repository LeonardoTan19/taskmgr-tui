//! Fixtures shared by page, widget and application tests.
use super::{FilterAction, PageAction, PageCtx, Pages};
use crate::collect::Snapshot;
use crossterm::event::{MouseEvent, MouseEventKind};
use ratatui::{Terminal, backend::TestBackend};

pub(crate) type TestTerminal = Terminal<TestBackend>;

pub(crate) fn test_terminal(width: u16, height: u16) -> TestTerminal {
    Terminal::new(TestBackend::new(width, height)).unwrap()
}

impl<'a> PageCtx<'a> {
    pub(crate) fn test(snapshot: &'a Snapshot) -> Self {
        Self {
            snapshot,
            readonly: false,
            message: None,
            confirm: None,
            recording: None,
            sidebar_collapsed: false,
            termination: "",
        }
    }

    pub(crate) fn read_only(snapshot: &'a Snapshot) -> Self {
        Self {
            readonly: true,
            ..Self::test(snapshot)
        }
    }
}

impl Pages {
    pub(crate) fn show(&mut self, term: &mut TestTerminal, ctx: &PageCtx<'_>) {
        term.draw(|frame| self.draw(frame, ctx)).unwrap();
    }
}

pub(crate) fn filter_actions(text: &str) -> impl Iterator<Item = PageAction> {
    use FilterAction::*;
    std::iter::once(Begin)
        .chain(text.chars().map(|c| Edit(super::TextEdit::Insert(c))))
        .chain([Apply])
        .map(PageAction::Filter)
}

pub(crate) fn mouse(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        column,
        row,
        modifiers: crossterm::event::KeyModifiers::NONE,
    }
}
