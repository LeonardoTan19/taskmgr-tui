use crate::{
    collect::{DomainView, SampleState},
    common::clean_name,
    config::keys::Binding as B,
    i18n::tr,
};
use ratatui::{Frame, layout::Rect, style::Stylize, widgets::Paragraph};

pub fn draw(
    frame: &mut Frame<'_>,
    area: Rect,
    message: Option<&str>,
    summary: impl FnOnce() -> String,
) {
    let text = message.map_or_else(summary, str::to_owned);
    frame.render_widget(Paragraph::new(clean_name(text.trim_start())).yellow(), area);
}

pub fn health<T, H>(domain: &DomainView<T, H>) -> Option<String> {
    let reason = match domain.state {
        SampleState::Ready => return None,
        SampleState::Pending => return Some(tr("listing.loading").into()),
        SampleState::Failed(error) => msg!("health.error", error = error),
        SampleState::Stopped => tr("health.stopped").into(),
    };
    let age = domain
        .sampled_instant
        .map(|t| msg!("health.age", seconds = t.elapsed().as_secs()))
        .unwrap_or_default();
    Some(format!("{reason}{age}"))
}

pub fn filter(value: &str, empty: bool, returning: bool) -> String {
    msg!(
        "filter.list",
        clear = B::Clear.label(),
        action = tr(if returning { "key.back" } else { "key.clear" }),
        filter = value,
        result = if empty { tr("listing.no_match") } else { "" }
    )
}
