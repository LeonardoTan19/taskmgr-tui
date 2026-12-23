use super::StartupPage;
use crate::{
    collect::DomainView,
    core::{Change, Entry},
};

impl StartupPage {
    pub(super) fn action<'a>(
        &self,
        view: &'a DomainView<Vec<Entry>>,
    ) -> Option<(&'a Change, &'static str)> {
        let change = self.list.selected(view)?.change.as_ref()?;
        let Change::Startup { enable, .. } = change else {
            return None;
        };
        Some((
            change,
            if *enable {
                "startup.actions.enable"
            } else {
                "startup.actions.disable"
            },
        ))
    }
}
