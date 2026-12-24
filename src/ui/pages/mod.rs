mod help;
mod network;
pub mod page;
pub(super) mod performance;
mod pointer;
mod router;
pub(crate) use router::Route;
pub(super) mod processes;
mod services;
mod settings;
pub(crate) use settings::{Outcome as SettingsIntent, SettingsPage};
mod startup;
#[cfg(test)]
mod tests;
mod users;
pub use crate::core::Domain as Tab;

#[cfg(test)]
use page::PageAction;
use page::{Page, PageCtx};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InputLayer {
    Confirmation,
    Settings(Option<crate::config::keys::Focus>),
    Filter,
    Help(Option<super::Control>),
    Page,
}

macro_rules! register_pages {
    ($($tab:ident => $vis:vis $field:ident: $page:ident, $full:literal, $short:literal;)+) => {
        #[derive(Default)]
        pub struct Pages {
            $($vis $field: $field::$page,)+
            pub(crate) settings: Option<SettingsPage>,
            pub active: Tab,
            entered: Option<Tab>,
            router: router::Router,
            pointer: Option<(u16, u16)>,
            hovered: Option<ratatui::layout::Rect>,
            screen: ratatui::layout::Rect,
            readonly: bool,
            confirming: bool,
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

impl Pages {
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
    // A pending confirmation owns input even if the window cannot show its buttons.
    pub(crate) fn input_layer(&self, confirming: bool) -> InputLayer {
        if confirming {
            InputLayer::Confirmation
        } else if let Some(settings) = &self.settings {
            InputLayer::Settings(settings.focus())
        } else if self.editing() {
            InputLayer::Filter
        } else if let Some(help) = &self.help {
            InputLayer::Help(help.selected())
        } else {
            InputLayer::Page
        }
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
    pub fn draw(&mut self, frame: &mut ratatui::Frame<'_>, ctx: &PageCtx<'_>) {
        self.confirming = ctx.confirm.is_some();
        if let Some(page) = self.settings.as_mut() {
            page.draw(frame, ctx.message);
            self.paint_hover(frame);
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
        let tabs_fit = super::layout::fits(area, Tab::Processes);
        self.tabs_width = if tabs_fit {
            super::widgets::tabs::width(area.width, ctx)
        } else {
            0
        };
        self.current_mut().render(enter, frame, ctx);
        // A narrower tab may still be reachable when this table cannot fit.
        if self.screen.is_empty() && tabs_fit && !self.confirming {
            let [title, body, ..] = super::layout::regions(area, false);
            frame.render_widget(ratatui::widgets::Clear, area);
            super::widgets::tabs::draw(frame, title, self.active, ctx, String::new());
            frame.render_widget(crate::i18n::tr("app.terminal_too_small"), body);
        }
        if self.screen.is_empty() {
            self.help = None;
        } else if let Some(mut help) = self.help.take() {
            help.draw(frame, self.current().menu());
            self.help = Some(help);
        }
        self.paint_hover(frame);
    }
}
