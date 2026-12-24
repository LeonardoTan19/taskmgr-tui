//! History holds only tab identities. PID links temporarily replace a page and
//! never replay a stale process target when navigating forward.
use super::{
    Page, PageCtx, Pages, Tab, network,
    page::{PageAction, PageIntent},
    processes,
};
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    Tab(Tab),
    Next,
    Previous,
    Back,
    Forward,
}

#[derive(Default)]
pub(super) struct Router {
    back: VecDeque<Tab>,
    forward: Vec<Tab>,
    saved: Option<Box<SavedPage>>,
}

impl Tab {
    pub(in crate::ui) fn adjacent(self, backwards: bool) -> Self {
        let order = Self::ORDER;
        let i = order.iter().position(|&tab| tab == self).unwrap();
        order[(i + if backwards { order.len() - 1 } else { 1 }) % order.len()]
    }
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
        match self.router.saved.as_deref_mut() {
            Some(SavedPage::Processes(page)) => page.set_mode(mode),
            _ => self.processes.set_mode(mode),
        }
    }

    pub(crate) fn switch_to(&mut self, tab: Tab) -> bool {
        self.route(Route::Tab(tab))
    }

    pub(crate) fn route(&mut self, route: Route) -> bool {
        use Route::*;
        let origin = match self.router.saved.as_deref() {
            Some(SavedPage::Processes(_)) => super::Tab::Network,
            Some(SavedPage::Network(_)) => super::Tab::Processes,
            None => self.active,
        };
        let tab = match route {
            Back if self.router.saved.is_some() => origin,
            Forward if self.router.saved.is_some() => return false,
            Back => {
                let Some(tab) = self.router.back.pop_back() else {
                    return false;
                };
                self.router.forward.push(origin);
                tab
            }
            Forward => {
                let Some(tab) = self.router.forward.pop() else {
                    return false;
                };
                self.router.back.push_back(origin);
                tab
            }
            Next | Previous | Tab(_) => {
                let tab = match route {
                    Tab(tab) => tab,
                    _ => self.active.adjacent(route == Previous),
                };
                if tab == self.active {
                    return false;
                }
                if tab != origin {
                    if self.router.back.len() == 64 {
                        self.router.back.pop_front();
                    }
                    self.router.back.push_back(origin);
                    self.router.forward.clear();
                }
                tab
            }
        };
        self.activate(tab);
        true
    }

    fn activate(&mut self, tab: Tab) {
        if tab != self.active {
            self.processes.close_inspector();
            if let Some(saved) = self.router.saved.take() {
                match *saved {
                    SavedPage::Processes(page) => self.processes = page,
                    SavedPage::Network(page) => self.network = page,
                }
            }
            self.active = tab;
            self.entered = None;
            self.clear_hover();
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
        self.entered = None;
        self.clear_hover();
        self.router.saved = Some(Box::new(saved));
        None
    }

    pub fn handle(&mut self, action: PageAction, ctx: &PageCtx<'_>) -> Option<PageIntent> {
        use crate::ui::{FilterAction, ProcessAction};
        if self.active == Tab::Processes && self.processes.inspecting() {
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
    fn history_follows_visits_and_discards_the_abandoned_branch() {
        let mut pages = Pages::default();
        assert!(!pages.route(Route::Back));
        pages.switch_to(Tab::Network);
        pages.switch_to(Tab::Services);
        assert!(!pages.switch_to(Tab::Services));
        assert!(pages.route(Route::Back));
        assert_eq!(pages.active, Tab::Network);
        assert!(pages.route(Route::Back));
        assert_eq!(pages.active, Tab::Processes);
        assert!(pages.route(Route::Forward));
        assert_eq!(pages.active, Tab::Network);
        assert!(!pages.switch_to(Tab::Network));
        assert!(pages.route(Route::Forward));
        assert_eq!(pages.active, Tab::Services);
        pages.route(Route::Back);
        pages.route(Route::Next);
        assert_eq!(pages.active, Tab::Processes);
        assert!(!pages.route(Route::Forward));
        pages.route(Route::Previous);
        assert_eq!(pages.active, Tab::Network);
    }

    #[test]
    fn history_is_bounded_even_after_continuous_scrolling() {
        let mut pages = Pages::default();
        for _ in 0..200 {
            pages.route(Route::Next);
        }
        for _ in 0..64 {
            assert!(pages.route(Route::Back));
        }
        assert!(!pages.route(Route::Back));
        for _ in 0..64 {
            assert!(pages.route(Route::Forward));
        }
        assert!(!pages.route(Route::Forward));
    }
}
