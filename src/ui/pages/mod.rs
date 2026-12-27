mod help;
mod network;
pub mod page;
pub(super) mod performance;
mod pointer;
pub mod preview;
mod router;
pub(crate) use router::Route;
pub(super) mod processes;
mod services;
mod settings;
pub(crate) use settings::{Outcome as SettingsIntent, SettingsPage};
mod sessions;
mod startup;
mod storage;
mod system;
#[cfg(test)]
mod tests;
use crate::core::Domain;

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
    ($($tab:ident => $vis:vis $field:ident: $page:ident, $full:literal, $short:literal;)+
        @subpages $($sub:tt)*) => {
        impl Tab {
            pub const ORDER: [Self; [$(stringify!($tab),)+ "settings"].len()] =
                [$(Self::$tab,)+ Self::Settings];
        }
        register_pages!(@all $($tab => $vis $field: $page, $full, $short;)+ $($sub)*);
    };
    (@all $($tab:ident => $vis:vis $field:ident: $page:ident, $full:literal, $short:literal;)+) => {
        #[derive(Default)]
        pub struct Pages {
            $($vis $field: $field::$page,)+
            pub(crate) settings: Option<SettingsPage>,
            /// Sampling remains on the last live domain while settings is open.
            pub active: Domain,
            entered: Option<Tab>,
            router: router::Router,
            pointer: Option<(u16, u16)>,
            hovered: Option<ratatui::layout::Rect>,
            fits: bool,
            readonly: bool,
            confirming: bool,
            sidebar_collapsed: bool,
            tab_bar: ratatui::layout::Rect,
            pub(crate) help: Option<help::Help>,
        }

        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Tab { $($tab,)+ Settings }

        impl From<Domain> for Tab {
            fn from(domain: Domain) -> Self {
                match domain { $(Domain::$tab => Self::$tab,)+ }
            }
        }

        impl Tab {
            pub(crate) fn domain(self) -> Option<Domain> {
                match self { $(Self::$tab => Some(Domain::$tab),)+ Self::Settings => None }
            }

            pub fn all() -> impl Iterator<Item = Self> {
                [$(Self::$tab,)+ Self::Settings].into_iter()
            }

            pub fn name(self) -> &'static str {
                match self { $(Self::$tab => stringify!($field),)+ Self::Settings => "settings" }
            }

            pub(in crate::ui) fn labels(self) -> (&'static str, &'static str) {
                use crate::i18n::tr;
                match self {
                    $(Self::$tab => (tr($full), tr($short)),)+ Self::Settings => (tr("settings.title"), "⚙"),
                }
            }
        }

        impl Pages {
            fn current(&self) -> &dyn Page {
                match self.active { $(Domain::$tab => &self.$field,)+ }
            }
            fn current_mut(&mut self) -> &mut dyn Page {
                match self.active { $(Domain::$tab => &mut self.$field,)+ }
            }
        }
    };
}

register_pages! {
    Processes => pub processes: ProcessPage, "tabs.processes", "tabs.processes_short";
    Performance => performance: PerformancePage, "tabs.performance", "tabs.performance_short";
    Services => services: ServicesPage, "tabs.services", "tabs.services_short";
    Startup => startup: StartupPage, "tabs.startup", "tabs.startup_short";
    Sessions => sessions: SessionsPage, "tabs.sessions", "tabs.sessions_short";
    Network => network: NetworkPage, "tabs.network", "tabs.network_short";
    @subpages
    System => system: SystemPage, "tabs.system", "tabs.system_short";
}

impl Pages {
    pub(crate) fn status_age(
        &self,
        snapshot: &crate::collect::Snapshot,
    ) -> Option<(u64, [bool; 3])> {
        fn stale<T, H>(view: &crate::collect::DomainView<T, H>) -> Option<u64> {
            super::widgets::status_bar::age(view).map(|age| age.as_secs())
        }
        if self.settings.is_some() || !self.fits || self.confirming {
            return None;
        }
        let mut stale_headers = [false; 3];
        let age = match self.active {
            Domain::Performance => self.performance.status_age(snapshot),
            Domain::Processes => {
                stale_headers = [
                    stale(&snapshot.system).is_some(),
                    stale(&snapshot.disks).is_some(),
                    stale(&snapshot.networks).is_some(),
                ];
                stale(&snapshot.processes).or_else(|| stale_headers.contains(&true).then_some(0))
            }
            Domain::Services => stale(&snapshot.services),
            Domain::Startup => stale(&snapshot.startup),
            Domain::Sessions => stale(&snapshot.sessions),
            Domain::Network => stale(&snapshot.endpoints),
            Domain::System => snapshot
                .machine
                .sampled_instant
                .map(|t| t.elapsed().as_secs())
                .or_else(|| stale(&snapshot.system)),
        };
        age.map(|seconds| (seconds, stale_headers))
    }

    /// Called only when neither the snapshot, input nor the status has changed.
    pub fn prepare_chart_tick(&mut self, now: std::time::Instant) -> bool {
        self.performance.reuse_metric = self.tab() == Tab::Performance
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
        self.current().input().editing
    }
    pub fn confirm_visible(&self) -> bool {
        self.fits && self.confirming && self.current().input().confirming
    }
    pub fn focus(&self) -> crate::config::keys::Focus {
        self.current().input().focus
    }
    pub fn draw(&mut self, frame: &mut ratatui::Frame<'_>, ctx: &PageCtx<'_>) {
        self.confirming = ctx.confirm.is_some();
        let ctx = &PageCtx {
            sidebar_collapsed: self.sidebar_collapsed,
            ..*ctx
        };
        let area = frame.area();
        if super::layout::desktop(area) {
            frame.buffer_mut().set_style(
                area,
                ratatui::style::Style::new()
                    .bg(super::theme::CONTENT)
                    .fg(super::theme::TEXT),
            );
        }

        let tab = self.tab();
        self.readonly = ctx.readonly;
        self.entered = Some(tab);
        self.tab_bar = super::widgets::tabs::area(area, ctx);
        self.fits = super::layout::fits(area, tab);
        self.performance.next_column = None;
        if self.settings.is_none() {
            self.current_mut().on_snapshot(ctx);
        }
        if !self.fits {
            self.performance.reuse_metric = false;
            let mut notice = area;
            if !self.confirming && !self.tab_bar.is_empty() {
                let [title, body, ..] = super::layout::regions(area, false);
                super::widgets::tabs::draw(frame, title, tab, ctx, String::new());
                notice = body;
            }
            let message = if self.confirming {
                "confirmation.resize_or_cancel"
            } else {
                "app.terminal_too_small"
            };
            frame.render_widget(crate::i18n::tr(message), notice);
        } else if let Some(page) = &mut self.settings {
            page.draw(frame, ctx);
        } else {
            self.current_mut().draw(frame, ctx);
        }
        if !self.fits || self.confirming {
            self.help = None;
        } else if let Some(mut help) = self.help.take() {
            help.draw(frame, &self.current().input().shortcuts.menu);
            self.help = Some(help);
        }
        self.paint_hover(frame);
    }
}
