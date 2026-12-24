mod help;
mod network;
pub mod page;
pub(super) mod performance;
pub(super) mod processes;
mod services;
mod settings;
pub(crate) use settings::{Outcome as SettingsIntent, SettingsPage};
mod startup;
#[cfg(test)]
mod tests;
mod users;
pub use crate::core::Domain as Tab;

use page::{Page, PageAction, PageCtx, PageIntent};

macro_rules! register_pages {
    ($($tab:ident => $vis:vis $field:ident: $page:ident, $full:literal, $short:literal;)+) => {
        #[derive(Default)]
        pub struct Pages {
            $($vis $field: $field::$page,)+
            pub(crate) settings: Option<SettingsPage>,
            pub active: Tab,
            entered: Option<Tab>,
            saved: Option<Box<SavedPage>>,
            screen: ratatui::layout::Rect,
            readonly: bool,
            tabs_width: u16,
            pub(crate) help: Option<help::Help>,
        }

        impl Tab {
            pub const ORDER: [Self; [$(Self::$tab),+].len()] = [$(Self::$tab),+];

            pub(in crate::ui) fn labels(self) -> (&'static str, &'static str) {
                use crate::i18n::tr;
                match self {
                    $(Self::$tab => (tr($full), tr($short)),)+
                }
            }
        }

        impl Pages {
            fn current(&self) -> &dyn Page {
                match self.active { $(Tab::$tab => &self.$field,)+ }
            }
            fn current_mut(&mut self) -> &mut dyn Page {
                match self.active { $(Tab::$tab => &mut self.$field,)+ }
            }
        }
    };
}

register_pages! {
    Processes => pub processes: ProcessPage, "tabs.processes", "tabs.processes_short";
    Performance => performance: PerformancePage, "tabs.performance", "tabs.performance_short";
    Services => services: ServicesPage, "tabs.services", "tabs.services_short";
    Startup => startup: StartupPage, "tabs.startup", "tabs.startup_short";
    Sessions => users: UsersPage, "tabs.sessions", "tabs.sessions_short";
    Network => network: NetworkPage, "tabs.network", "tabs.network_short";
}

// A linked view temporarily replaces the destination. The source page stays
// intact and reconciles its selection against the latest rows on re-entry.
enum SavedPage {
    Processes(processes::ProcessPage),
    Network(network::NetworkPage),
}

impl Pages {
    pub(crate) fn set_process_mode(&mut self, mode: crate::config::ProcessMode) {
        // Configuration applies to the regular tab, even while inspecting an owner.
        match self.saved.as_deref_mut() {
            Some(SavedPage::Processes(page)) => page.set_mode(mode),
            _ => self.processes.set_mode(mode),
        }
    }

    pub(crate) fn switch_to(&mut self, tab: Tab) {
        if tab != self.active {
            self.processes.close_inspector();
            if let Some(saved) = self.saved.take() {
                match *saved {
                    SavedPage::Processes(page) => self.processes = page,
                    SavedPage::Network(page) => self.network = page,
                }
            }
            self.active = tab;
        }
    }

    fn related(&mut self, ctx: &PageCtx<'_>) -> Option<PageIntent> {
        use std::mem::replace;
        let saved = match self.active {
            Tab::Network => {
                let row = self.network.list.selected(&ctx.snapshot.endpoints)?;
                let Some(owner) = &row.owner else {
                    return Some(PageIntent::Notice(crate::i18n::tr("network.unknown_owner")));
                };
                self.active = Tab::Processes;
                SavedPage::Processes(replace(
                    &mut self.processes,
                    processes::ProcessPage::for_owner(owner.pid),
                ))
            }
            Tab::Processes => {
                let row = self
                    .processes
                    .selected(ctx.snapshot)
                    .filter(|row| !row.exited)?;
                let mut page = network::NetworkPage::default();
                page.list.returning = true;
                page.list.filter.set(format!("pid={}", row.key.pid));
                self.active = Tab::Network;
                SavedPage::Network(replace(&mut self.network, page))
            }
            _ => return None,
        };
        self.saved = Some(Box::new(saved));
        None
    }

    pub(crate) fn status_age(&self, snapshot: &crate::collect::Snapshot) -> Option<u64> {
        fn stale<T>(view: &crate::collect::DomainView<T>) -> Option<u64> {
            super::widgets::status_bar::age(view).map(|age| age.as_secs())
        }
        if self.settings.is_some() || self.screen.is_empty() {
            return None;
        }
        match self.active {
            Tab::Performance => self.performance.status_age(snapshot),
            Tab::Processes => stale(&snapshot.processes),
            Tab::Services => stale(&snapshot.services),
            Tab::Startup => stale(&snapshot.startup),
            Tab::Sessions => stale(&snapshot.sessions),
            Tab::Network => stale(&snapshot.endpoints),
        }
    }

    /// Called only when neither the snapshot, input nor the status has changed.
    pub(crate) fn prepare_chart_tick(&mut self, now: std::time::Instant) -> bool {
        self.performance.reuse_metric = self.active == Tab::Performance
            && self.settings.is_none()
            && self
                .performance
                .next_column
                .is_some_and(|deadline| now >= deadline);
        self.performance.reuse_metric
    }

    pub fn set_history_window(&mut self, window: std::time::Duration) {
        self.performance.window = Some(window);
    }
    pub fn editing(&self) -> bool {
        self.current().editing()
    }
    pub fn confirm_visible(&self) -> bool {
        self.current().confirm_visible()
    }
    pub fn focus(&self) -> crate::config::keys::Focus {
        self.current().focus()
    }
    pub fn handle(&mut self, action: PageAction, ctx: &PageCtx<'_>) -> Option<PageIntent> {
        use crate::ui::{FilterAction, ProcessAction};
        if self.active == Tab::Processes && self.processes.inspecting() {
            return Page::handle(&mut self.processes, action, ctx);
        }
        if self.saved.is_some()
            && matches!(
                action,
                PageAction::Related
                    | PageAction::Filter(FilterAction::Clear)
                    | PageAction::Processes(ProcessAction::Clear)
            )
            && self.focus() != crate::config::keys::Focus::Header
        {
            self.switch_to(if self.active == Tab::Network {
                Tab::Processes
            } else {
                Tab::Network
            });
            return None;
        }
        if action == PageAction::Related {
            return self.related(ctx);
        }
        self.current_mut().handle(action, ctx)
    }
    fn accepts_mouse(&self) -> bool {
        !self.screen.is_empty() && !self.editing() && self.entered == Some(self.active)
    }

    pub(crate) fn shortcut(
        &self,
        event: crossterm::event::MouseEvent,
    ) -> Option<crate::ui::Control> {
        use crossterm::event::{MouseButton, MouseEventKind};
        if event.kind != MouseEventKind::Down(MouseButton::Left) {
            return None;
        }
        if let Some(page) = &self.settings {
            return page.shortcuts.at(event.column, event.row);
        }
        if self.entered != Some(self.active) || (self.screen.is_empty() && !self.confirm_visible())
        {
            return None;
        }
        if let Some(help) = &self.help {
            return help.at(event.column, event.row);
        }
        let control = self.current().shortcut(event.column, event.row)?;
        let modal = self.editing() || self.confirm_visible();
        (modal != matches!(control, crate::ui::Control::Key(_))).then_some(control)
    }

    pub(crate) fn mouse(&mut self, event: crossterm::event::MouseEvent) -> bool {
        use crossterm::event::{MouseButton::Left, MouseEventKind::*};
        if !matches!(
            event.kind,
            Down(Left) | Up(Left) | Drag(Left) | ScrollUp | ScrollDown
        ) {
            return false;
        }
        if let Some(page) = self.settings.as_mut() {
            return page.mouse(event);
        }
        if let Some(help) = &mut self.help {
            match event.kind {
                ScrollUp => help.navigate(PageAction::Up),
                ScrollDown => help.navigate(PageAction::Down),
                _ => return false,
            }
            return true;
        }
        if !self.accepts_mouse() {
            return false;
        }
        if event.kind == Down(Left)
            && event.row == self.screen.y
            && let Some(tab) = crate::ui::widgets::chrome::tab_at(
                self.tabs_width,
                self.readonly,
                self.active,
                event.column,
            )
        {
            let changed = self.active != tab;
            self.switch_to(tab);
            return changed;
        }
        self.current_mut().mouse(event)
    }
    pub fn draw(&mut self, frame: &mut ratatui::Frame<'_>, ctx: &PageCtx<'_>) {
        if let Some(page) = self.settings.as_mut() {
            page.draw(frame, ctx.message);
            return;
        }
        let area = frame.area();
        self.screen = if super::layout::fits(area, self.active) && ctx.confirm.is_none() {
            area
        } else {
            Default::default()
        };
        self.readonly = ctx.readonly;
        let enter = self.entered.replace(self.active) != Some(self.active);
        self.tabs_width = super::widgets::chrome::tabs_width(area.width, ctx);
        self.current_mut().render(enter, frame, ctx);
        if self.screen.is_empty() {
            self.help = None;
        } else if let Some(mut help) = self.help.take() {
            help.draw(frame, self.current().menu());
            self.help = Some(help);
        }
    }
}
