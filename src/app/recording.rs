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
                tr("record.saved"),
                crate::common::clean_name(&rec.path.to_string_lossy())
            ),
            Err(e) => format!("{} · {e}", tr("record.failed")),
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
                return tr("process.wait").into();
            }
            let Some(row) = self.pages.processes.selected(&self.displayed) else {
                return tr("process.choose").into();
            };
            let Some(target) = crate::record::Target::bind(row) else {
                return tr("record.identity").into();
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
                    tr("record.start"),
                    crate::common::clean_name(&rec.path.to_string_lossy())
                );
                self.recording = Some(rec);
                message
            }
            Err(e) => format!("{} · {e}", tr("record.failed")),
        }
    }
}
