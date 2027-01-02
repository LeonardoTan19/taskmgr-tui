//! History holds only tab identities. PID links temporarily replace a page and
//! never replay a stale process target when navigating forward.
use super::{
    Domain, Page, PageCtx, Pages, Tab, network,
    page::{PageAction, PageIntent},
    processes,
};
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    ToggleSystem,
    Back,
    Forward,
}

#[derive(Default)]
pub(super) struct Router {
    back: VecDeque<Domain>,
    forward: VecDeque<Domain>,
    saved: Option<Box<SavedPage>>,
}

impl Tab {
    pub(in crate::ui) fn main_tab(self) -> Self {
        if self == Self::System {
            Self::Performance
        } else {
            self
        }
    }

    pub(crate) fn adjacent(self, backwards: bool) -> Self {
        let order = Self::ORDER;
        let i = order
            .iter()
            .position(|&tab| tab == self.main_tab())
            .unwrap();
        order[(i + if backwards { order.len() - 1 } else { 1 }) % order.len()]
    }
}

// A linked view temporarily replaces the destination. The source page stays
// intact and reconciles its selection against the latest rows on re-entry.
enum SavedPage {
    Processes(Domain, processes::ProcessPage),
    Network(network::NetworkPage),
}

impl Pages {
    pub(crate) fn tab(&self) -> Tab {
        if self.settings.is_some() {
            Tab::Settings
        } else {
            self.active.into()
        }
    }

    pub(crate) fn set_process_mode(&mut self, mode: crate::config::ProcessMode) {
        // Configuration applies to the regular tab, even while inspecting an owner.
        match self.router.saved.as_deref_mut() {
            Some(SavedPage::Processes(_, page)) => page.set_mode(mode),
            _ => self.processes.set_mode(mode),
        }
    }

    pub(crate) fn set_hide_unknown_connections(&mut self, hide: bool) {
        self.network.set_hide_unknown_connections(hide);
        if let Some(SavedPage::Network(page)) = self.router.saved.as_deref_mut() {
            page.set_hide_unknown_connections(hide);
        }
    }

    fn origin(&self) -> Domain {
        match self.router.saved.as_deref() {
            Some(SavedPage::Processes(from, _)) => *from,
            Some(SavedPage::Network(_)) => Domain::Processes,
            None => self.active,
        }
    }

    pub(crate) fn switch_to(&mut self, tab: Domain) -> bool {
        let closed = self.settings.take().is_some();
        if tab == self.active {
            return closed;
        }
        let origin = self.origin();
        if tab != origin {
            let history = &mut self.router;
            if history.back.len() == 64 {
                history.back.pop_front();
            }
            history.back.push_back(origin);
            history.forward.clear();
        }
        self.activate(tab)
    }

    pub(crate) fn route(&mut self, route: Route) -> bool {
        use Route::*;
        let history = &mut self.router;
        let (from, to) = match route {
            ToggleSystem => {
                return match self.active {
                    Domain::Performance => self.switch_to(Domain::System),
                    Domain::System => self.switch_to(Domain::Performance),
                    _ => false,
                };
            }
            Back if history.saved.is_some() => return self.activate(self.origin()),
            Forward if history.saved.is_some() => return false,
            Back => (&mut history.back, &mut history.forward),
            Forward => (&mut history.forward, &mut history.back),
        };
        let Some(tab) = from.pop_back() else {
            return false;
        };
        to.push_back(self.active);
        self.activate(tab)
    }

    fn activate(&mut self, tab: Domain) -> bool {
        self.processes.close_inspector();
        if let Some(saved) = self.router.saved.take() {
            match *saved {
                SavedPage::Processes(_, page) => self.processes = page,
                SavedPage::Network(page) => self.network = page,
            }
        }
        self.active = tab;
        self.entered = None;
        self.clear_hover();
        true
    }

    fn related(&mut self, ctx: &PageCtx<'_>) -> Option<PageIntent> {
        use std::mem::replace;
        if self.active == Domain::System {
            let (category, id) = self.system.target()?;
            self.performance.show_chart(ctx.snapshot, category, id);
            self.switch_to(Domain::Performance);
            return None;
        }
        let saved = match self.active {
            Domain::Network => {
                let row = self.network.list.selected(&ctx.snapshot.endpoints)?;
                let Some(owner) = &row.owner else {
                    return Some(PageIntent::Notice(crate::i18n::tr("network.unknown_owner")));
                };
                self.activate(Domain::Processes);
                SavedPage::Processes(
                    Domain::Network,
                    replace(
                        &mut self.processes,
                        processes::ProcessPage::for_owner(owner.pid),
                    ),
                )
            }
            Domain::History => {
                if self.history.toggle_selected_group() {
                    return None;
                }
                let target = self.history.selected_process_for_jump()?;
                let verified_live = target.identity_verified
                    && !target.exited
                    && ctx.snapshot.processes.data.as_deref().is_some_and(|rows| {
                        rows.iter().any(|live| {
                            !live.exited
                                && live.key.pid == target.pid
                                && live.key.start_time == target.start_time
                        })
                    });
                if !verified_live {
                    return Some(PageIntent::Notice(crate::i18n::tr(
                        "history.process_not_running",
                    )));
                }
                let pid = target.pid;
                self.activate(Domain::Processes);
                SavedPage::Processes(
                    Domain::History,
                    replace(&mut self.processes, processes::ProcessPage::for_owner(pid)),
                )
            }
            Domain::Processes => {
                let row = self
                    .processes
                    .selected(ctx.snapshot)
                    .filter(|row| !row.exited)?;
                let mut page = network::NetworkPage::default();
                page.list.returning = true;
                page.list.filter.set(format!("pid={}", row.key.pid));
                self.activate(Domain::Network);
                SavedPage::Network(replace(&mut self.network, page))
            }
            _ => return None,
        };
        self.router.saved = Some(Box::new(saved));
        None
    }

    pub fn handle(&mut self, action: PageAction, ctx: &PageCtx<'_>) -> Option<PageIntent> {
        use crate::ui::{FilterAction, ProcessAction};
        if self.active == Domain::Processes && self.processes.inspecting() {
            return Page::handle(&mut self.processes, action, ctx);
        }
        if self.router.saved.is_some()
            && matches!(
                action,
                PageAction::Related
                    | PageAction::Filter(FilterAction::Clear)
                    | PageAction::Processes(ProcessAction::Clear)
            )
            && self.focus() != crate::config::keys::Focus::Header
        {
            self.route(Route::Back);
            return None;
        }
        if action == PageAction::Related {
            return self.related(ctx);
        }
        self.current_mut().handle(action, ctx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_discards_abandoned_branches_and_limits_round_trips() {
        let mut pages = Pages::default();
        assert!(!pages.route(Route::Back));
        pages.switch_to(Domain::Network);
        pages.switch_to(Domain::Services);
        assert!(!pages.switch_to(Domain::Services));
        assert!(pages.route(Route::Back));
        assert_eq!(pages.active, Domain::Network);
        assert!(pages.route(Route::Back));
        assert_eq!(pages.active, Domain::Processes);
        assert!(pages.route(Route::Forward));
        assert_eq!(pages.active, Domain::Network);
        assert!(!pages.switch_to(Domain::Network));
        assert!(pages.route(Route::Forward));
        assert_eq!(pages.active, Domain::Services);
        pages.route(Route::Back);
        pages.switch_to(Domain::Processes);
        assert_eq!(pages.active, Domain::Processes);
        assert!(!pages.route(Route::Forward));
        pages.switch_to(Domain::Network);
        assert_eq!(pages.active, Domain::Network);

        // Overflow the history and traverse the entire retained range both ways.
        for tab in Tab::ORDER
            .into_iter()
            .filter_map(Tab::domain)
            .cycle()
            .take(200)
        {
            pages.switch_to(tab);
        }
        for direction in [Route::Back, Route::Forward] {
            for step in 1..=64 {
                assert!(pages.route(direction), "{direction:?} step {step}");
            }
            assert!(
                !pages.route(direction),
                "{direction:?} exceeded history limit"
            );
        }
    }
}
