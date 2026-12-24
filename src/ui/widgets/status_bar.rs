use crate::{
    collect::{DomainView, SampleState},
    common::clean_name,
    i18n::tr,
};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Stylize},
    widgets::Paragraph,
};

#[derive(Clone)]
pub enum Status {
    Loading,
    Warning(String),
    Error(String),
}

pub fn draw(
    frame: &mut Frame<'_>,
    area: Rect,
    message: Option<&str>,
    status: Option<Status>,
    summary: impl FnOnce() -> String,
) {
    if area.is_empty() {
        return;
    }
    let with_notice = |mut reason: String| {
        if let Some(message) = message {
            reason.push_str(" · ");
            reason.push_str(message);
        }
        reason
    };
    let (text, color) = match status {
        Some(Status::Error(reason)) => (with_notice(reason), Color::LightRed),
        Some(Status::Warning(reason)) => (with_notice(reason), Color::Yellow),
        Some(Status::Loading) if message.is_none() => {
            (tr("sampling.loading").to_owned(), Color::Gray)
        }
        _ => (message.map_or_else(summary, str::to_owned), Color::Gray),
    };
    frame.render_widget(
        Paragraph::new(clean_name(text.trim_start())).fg(color),
        area,
    );
}

pub fn age<T, H>(domain: &DomainView<T, H>) -> Option<std::time::Duration> {
    domain.sampled_instant.map(|t| t.elapsed()).filter(|age| {
        domain.state != SampleState::Ready
            || (!domain.interval.is_zero() && *age > domain.interval.saturating_mul(3))
    })
}

pub fn health<T, H>(domain: &DomainView<T, H>) -> Option<Status> {
    let reason = match domain.state {
        SampleState::Ready => {
            return age(domain)
                .map(|age| Status::Warning(msg!("sampling.stale", seconds = age.as_secs())));
        }
        SampleState::Pending => return Some(Status::Loading),
        SampleState::Failed(error) => msg!("sampling.error", error = error),
        SampleState::Stopped => tr("sampling.stopped").into(),
    };
    let age = domain
        .sampled_instant
        .map(|t| msg!("sampling.last_updated", seconds = t.elapsed().as_secs()))
        .unwrap_or_default();
    Some(Status::Error(format!("{reason}{age}")))
}

pub fn filter(value: &str, count: usize) -> String {
    msg!("filter.list", filter = value, count = count)
}
