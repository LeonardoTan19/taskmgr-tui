use super::ServicesPage;
use crate::{
    collect::DomainView,
    core::{Change, Entry},
};

impl ServicesPage {
    pub(super) fn action<'a>(
        &self,
        view: &'a DomainView<Vec<Entry>>,
    ) -> Option<(&'a Change, &'static str)> {
        let change = self.list.selected(view)?.change.as_ref()?;
        let Change::Service { start, .. } = change else {
            return None;
        };
        Some((
            change,
            if *start {
                "services.actions.start"
            } else {
                "services.actions.stop"
            },
        ))
    }
}
