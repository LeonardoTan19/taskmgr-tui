use super::{Playback, analysis, reader::Frame};
use crate::{i18n::tr, terminal::Session};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::{
    layout::{Constraint, Layout},
    style::Stylize,
    widgets::Paragraph,
};
use std::{
    io,
    time::{Duration, Instant},
};

fn details(frame: &Frame) -> Vec<String> {
    analysis::points(&frame.row)
        .into_iter()
        .map(|p| {
            let value = p
                .value
                .as_number()
                .map(ToString::to_string)
                .unwrap_or_else(|| "—".into());
            format!("{}  {value}  {}", p.label(), p.state).replace(char::is_control, " ")
        })
        .collect()
}

impl Playback {
    pub fn run(&mut self, terminal: &mut Session) -> io::Result<()> {
        let rec = &mut self.primary;
        let last = rec.count - 1;
        let mut index = rec.lower_bound(*self.range.start())?.min(last);
        let mut frame = rec.at(index)?;
        let mut lines = details(&frame);
        let mut summary = false;
        let mut scroll = 0usize;
        let mut playing = false;
        let mut speed = 1.0f64;
        // Keep the playhead independent of sample boundaries across pause and speed changes.
        let mut position = frame.ms as f64;
        let mut updated = Instant::now();
        let mut upcoming = None;
        while !terminal.interrupted() {
            let status = self.primary.status("A");
            let title = format!(
                "{}  {}/{}  {} ms  {} {speed}×  [{}–{} ms] {}",
                tr("replay.title"),
                index + 1,
                last + 1,
                frame.ms,
                if playing { "▶" } else { "Ⅱ" },
                self.range.start(),
                self.range.end(),
                if self.other.is_some() { "A+B" } else { "" }
            );
            terminal.draw(|f| {
                let [head, info, body, help] = Layout::vertical([
                    Constraint::Length(1),
                    Constraint::Length(1),
                    Constraint::Min(1),
                    Constraint::Length(2),
                ])
                .areas(f.area());
                scroll = scroll.min(lines.len().saturating_sub(1));
                f.render_widget(Paragraph::new(title).black().on_cyan(), head);
                f.render_widget(Paragraph::new(status).yellow(), info);
                f.render_widget(
                    Paragraph::new(
                        lines
                            .iter()
                            .skip(scroll)
                            .take(body.height as usize)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join("\n"),
                    )
                    .wrap(ratatui::widgets::Wrap { trim: false }),
                    body,
                );
                f.render_widget(Paragraph::new(tr("replay.help")).cyan(), help);
            })?;
            let mut target = index;
            if playing && index < last {
                if upcoming.is_none() {
                    upcoming = Some(self.primary.at(index + 1)?);
                }
                let next = upcoming.as_ref().unwrap();
                let remaining =
                    (next.ms as f64 - position) / speed / 1000.0 - updated.elapsed().as_secs_f64();
                if !event::poll(Duration::from_secs_f64(remaining.clamp(0.0, 1.0)))? {
                    if remaining <= 1.0 {
                        frame = upcoming.take().unwrap();
                        index += 1;
                        lines = details(&frame);
                        playing = index < last;
                    }
                    continue;
                }
            } else {
                while !event::poll(Duration::from_millis(100))? {
                    if terminal.interrupted() {
                        return Ok(());
                    }
                }
            }
            let Event::Key(key) = event::read()? else {
                continue;
            };
            if key.kind == KeyEventKind::Release {
                continue;
            }
            if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
                break;
            }
            let now = Instant::now();
            if playing {
                position += now.duration_since(updated).as_secs_f64() * 1000.0 * speed;
            }
            updated = now;
            use KeyCode::*;
            match key.code {
                Char('q') | Esc => break,
                Up => scroll = scroll.saturating_sub(1),
                Down => scroll += 1,
                Char('s') => {
                    playing = false;
                    summary = !summary;
                    scroll = 0;
                    lines = if summary {
                        self.summary()?
                    } else {
                        details(&frame)
                    };
                }
                _ if summary => continue,
                Char(' ') => {
                    playing = !playing && index < last;
                }
                Char('+') | Char('=') => {
                    speed = (speed * 2.0).min(16.0);
                }
                Char('-') => {
                    speed = (speed / 2.0).max(0.25);
                }
                Char('[') => self.range = frame.ms..=frame.ms.max(*self.range.end()),
                Char(']') => self.range = frame.ms.min(*self.range.start())..=frame.ms,
                Left => target = index.saturating_sub(1),
                Right => target = (index + 1).min(last),
                Home => target = 0,
                End => target = last,
                PageUp => {
                    target = self
                        .primary
                        .lower_bound(frame.ms.saturating_sub(10000))?
                        .min(index.saturating_sub(1))
                }
                PageDown => {
                    target = self
                        .primary
                        .lower_bound(frame.ms.saturating_add(10000))?
                        .min(last)
                }
                _ => continue,
            }
            if target != index {
                playing = false;
                index = target;
                frame = self.primary.at(index)?;
                position = frame.ms as f64;
                upcoming = None;
                lines = details(&frame);
            }
        }
        Ok(())
    }
}
