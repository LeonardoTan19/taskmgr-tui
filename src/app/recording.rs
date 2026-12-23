use super::dispatch::State;
use crate::{
    collect::{SampleState, Sampler},
    config::Settings,
    i18n::tr,
};
impl State {
    pub(super) fn stop_recording(&mut self) -> String {
        let mut rec = self.recording.take().expect("active recording");
        match rec.stop() {
            Ok(()) => format!(
                "{} · {}",
                tr("recording.saved"),
                crate::common::clean_name(&rec.path.to_string_lossy())
            ),
            Err(e) => format!("{} · {e}", tr("recording.failed")),
        }
    }
    pub(super) fn toggle_recording(
        &mut self,
        process: bool,
        sampler: &Sampler,
        settings: &Settings,
    ) -> String {
        if self.recording.is_some() {
            return self.stop_recording();
        }
        let target = if process {
            if self.displayed.processes.state != SampleState::Ready {
                return tr("processes.wait_for_refresh").into();
            }
            let Some(row) = self.pages.processes.selected(&self.displayed) else {
                return tr("processes.selection_required").into();
            };
            let Some(target) = crate::record::Target::bind(row) else {
                return tr("recording.unverified_process").into();
            };
            Some(target)
        } else {
            None
        };
        match crate::record::Recorder::start(
            sampler,
            settings,
            target,
            None,
            settings.record_interval,
            None,
        ) {
            Ok(rec) => {
                let message = format!(
                    "{} · {}",
                    tr("recording.active"),
                    crate::common::clean_name(&rec.path.to_string_lossy())
                );
                self.recording = Some(rec);
                message
            }
            Err(e) => format!("{} · {e}", tr("recording.failed")),
        }
    }
}
