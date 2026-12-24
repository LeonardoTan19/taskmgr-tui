use super::dispatch::{Effect, State};
use crate::{
    collect::SampleState,
    commands::Request,
    core::{Change, ProcessRow, ProcessTarget},
    i18n::tr,
    ui::{Dialog, PageIntent},
};

pub(super) enum Pending {
    Change(Change),
    Process {
        root: ProcessRow,
        targets: Vec<ProcessTarget>,
        tree: bool,
    },
}

impl Pending {
    pub fn dialog(&self) -> Dialog<'_> {
        match self {
            Self::Process {
                root,
                tree,
                targets,
            } => Dialog::Process(root, tree.then_some(targets.len())),
            Self::Change(change) => Dialog::Change(change),
        }
    }
    fn request(self) -> Request {
        match self {
            Self::Process { targets, .. } => Request::Processes(targets),
            Self::Change(change) => Request::Change(change),
        }
    }
}

impl State {
    pub(super) fn confirm(&mut self, readonly: bool) -> Effect {
        if readonly {
            self.pending = None;
            return Effect::Notice(tr("commands.readonly"));
        }
        if !self.pages.confirm_visible() {
            return Effect::Redraw;
        }
        self.pending
            .take()
            .map_or(Effect::Redraw, |p| Effect::Submit(p.request()))
    }

    pub(super) fn handle_intent(
        &mut self,
        intent: PageIntent,
        readonly: bool,
        clicked: bool,
    ) -> Effect {
        let tree = match intent {
            PageIntent::Copy(text) => return Effect::Copy(text),
            _ if readonly => return Effect::Notice(tr("commands.readonly")),
            PageIntent::Terminate { tree } => tree,
            PageIntent::Notice(text) => return Effect::Notice(text),
            PageIntent::Change(change) => {
                return self.prepare(Pending::Change(change), clicked);
            }
        };
        if self.displayed.processes.state != SampleState::Ready {
            return Effect::Notice(tr("processes.wait_for_refresh"));
        }
        let page = &self.pages.processes;
        let Some(row) = page.selected(&self.displayed) else {
            return Effect::Notice(tr("processes.selection_required"));
        };
        let Some(targets) = page.targets(&self.displayed, tree) else {
            return Effect::Notice(tr("processes.termination.denied"));
        };
        self.prepare(
            Pending::Process {
                root: row.clone(),
                targets,
                tree,
            },
            clicked,
        )
    }

    fn prepare(&mut self, pending: Pending, clicked: bool) -> Effect {
        if self.skip_confirmation && !clicked {
            return Effect::Submit(pending.request());
        }
        self.pending = Some(pending);
        Effect::Redraw
    }
}
