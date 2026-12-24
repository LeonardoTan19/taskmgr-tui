mod ops;
mod state;
mod view;

use crate::{
    config::keys::Focus,
    ui::{Page, PageAction, PageCtx, PageIntent},
};
pub(super) use state::StartupPage;

impl Page for StartupPage {
    fn shortcut(&self, x: u16, y: u16) -> Option<crate::ui::Control> {
        self.list.shortcuts.at(x, y)
    }
    fn menu(&self) -> &[(crate::config::keys::Binding, &'static str)] {
        &self.list.shortcuts.menu
    }
    fn mouse(&mut self, event: crossterm::event::MouseEvent) -> bool {
        if self.details {
            use crossterm::event::MouseEventKind::*;
            match event.kind {
                ScrollUp => self.offset = self.offset.saturating_sub(3),
                ScrollDown => self.offset = self.offset.saturating_add(3),
                _ => return false,
            }
            return true;
        }
        self.list.mouse(event)
    }
    fn focus(&self) -> Focus {
        Focus::Startup
    }
    fn editing(&self) -> bool {
        self.list.filter.draft.is_some()
    }
    fn confirm_visible(&self) -> bool {
        self.confirm_visible
    }

    fn on_snapshot(&mut self, ctx: &PageCtx<'_>) {
        self.list.update(&ctx.snapshot.startup);
    }
    fn handle(&mut self, action: PageAction, ctx: &PageCtx<'_>) -> Option<PageIntent> {
        let view = &ctx.snapshot.startup;
        if action == PageAction::StartupDetail {
            self.details = !self.details;
            self.offset = 0;
            return None;
        }
        if self.details {
            if action == PageAction::Filter(crate::ui::FilterAction::Clear) {
                self.details = false;
            } else if let Some(offset) = crate::ui::widgets::selection::navigate(
                action,
                self.offset,
                true,
                self.lines,
                self.height,
            ) {
                self.offset = offset;
            }
            return None;
        }
        if action == PageAction::Toggle {
            let target = self.action(view).map(|(change, _)| change);
            return Some(PageIntent::change(view.state, target));
        }

        self.list.handle(action, view);
        None
    }
    fn draw(&mut self, frame: &mut ratatui::Frame<'_>, ctx: &PageCtx<'_>) {
        self.draw_list(frame, ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        collect::{SampleState, Snapshot},
        core::{Entry, EntryStatus, SourceError, StartupInfo},
        ui::FilterAction,
    };
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn filtered_details_keep_source_errors_and_never_toggle_read_only_items() {
        crate::i18n::select("en-US");
        let mut snapshot = Snapshot::default();
        snapshot.startup.state = SampleState::Ready;
        snapshot.startup.data = Some(
            vec![
                Entry::missing("Run32".into(), SourceError::Denied),
                Entry {
                    name: "demo".into(),
                    detail: "/demo.service".into(),
                    change: None,
                    status: EntryStatus::Startup(Box::new(StartupInfo {
                        source: "systemd",
                        scope: "user",
                        state: "static".into(),
                        command: "/demo --test".into(),
                        context: "ActiveState=active".into(),
                        reason: Some("startup.reason.static"),
                    })),
                },
            ]
            .into(),
        );
        let ctx = PageCtx {
            snapshot: &snapshot,
            readonly: false,
            message: None,
            confirm: None,
            recording: None,
            termination: "",
        };
        let mut page = StartupPage::default();
        let mut terminal = Terminal::new(TestBackend::new(100, 17)).unwrap();
        page.on_snapshot(&ctx);
        for (query, count) in [
            ("source=systemd", 1),
            ("scope=user", 1),
            ("status=enabled", 0),
            ("status=static", 1),
        ] {
            page.handle(PageAction::Filter(FilterAction::Clear), &ctx);
            page.handle(PageAction::Filter(FilterAction::Begin), &ctx);
            for c in query.chars() {
                page.handle(PageAction::Filter(FilterAction::Input(c)), &ctx);
            }
            page.handle(PageAction::Filter(FilterAction::Apply), &ctx);
            assert_eq!(page.list.position().1, count);
            terminal.draw(|frame| page.draw(frame, &ctx)).unwrap();
            let text = terminal.backend().to_string();
            assert!(text.contains("Run32") && !text.contains("--test"));
        }
        assert!(matches!(
            page.handle(PageAction::Toggle, &ctx),
            Some(PageIntent::Notice(_))
        ));
        page.handle(PageAction::StartupDetail, &ctx);
        terminal.draw(|frame| page.draw(frame, &ctx)).unwrap();
        let text = terminal.backend().to_string();
        for s in [
            "Run32",
            "/demo.service",
            "/demo --test",
            "ActiveState=active",
            "Read only",
        ] {
            assert!(text.contains(s), "{text}");
        }
        page.handle(PageAction::Filter(FilterAction::Clear), &ctx);
        assert!(!page.details);
        assert_eq!(page.list.filter.text(), "status=static");
    }
}
