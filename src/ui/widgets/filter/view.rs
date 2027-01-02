use super::FilterState;
use crate::{
    i18n::tr,
    query::{field::Searchable, split_condition},
    ui::{
        layout,
        theme::{self, palette},
        widgets::{
            editor::TextInput,
            shortcuts::{Control, Hint, Shortcuts},
        },
    },
};
use ratatui::{
    Frame,
    layout::Rect,
    style::Stylize,
    text::{Line, Span},
    widgets::{Clear, Paragraph},
};

const MAX_ROWS: usize = 3;

fn popup(screen: Rect) -> bool {
    screen.width >= 30 && screen.height >= 14
}

fn syntax<R: Searchable>(text: &str, error: Option<usize>) -> Line<'static> {
    use crate::query::syntax::{Kind, tokens};
    let mut line = Line::default();
    let Ok(tokens) = tokens(text) else {
        return Line::from(text.to_owned().light_red().underlined());
    };
    let mut end = 0;
    for token in tokens {
        line.push_span(text[end..token.start].to_owned());
        let part = token.text;
        end = token.start + part.len();
        if error == Some(token.start) {
            line.push_span(part.to_owned().light_red().underlined());
        } else if token.kind != Kind::Atom {
            line.push_span(part.to_owned().fg(palette().secondary).bold());
        } else if let Some((name, op, _)) = split_condition(part)
            && R::field(name).is_some()
        {
            let rest = &part[name.len()..];
            let op_end = rest.len() - rest.trim_start().len() + op.len();
            line.push_span(name.to_owned().fg(palette().accent));
            line.push_span(rest[..op_end].to_owned().fg(palette().secondary).bold());
            line.push_span(rest[op_end..].to_owned().fg(theme::TEXT));
        } else {
            line.push_span(part.to_owned().fg(theme::TEXT));
        }
    }
    line.push_span(text[end..].to_owned());
    line
}

// Clip after tokenization so a hidden opening quote cannot change the
// highlighting of the visible part of a long expression.
fn append_range(line: &mut Line<'static>, styled: &Line<'_>, range: std::ops::Range<usize>) {
    let mut offset = 0;
    for span in &styled.spans {
        let end = offset + span.content.len();
        let start = offset.max(range.start);
        let stop = end.min(range.end);
        if start < stop {
            line.push_span(Span::styled(
                span.content[start - offset..stop - offset].to_owned(),
                span.style,
            ));
        }
        offset = end;
        if offset >= range.end {
            break;
        }
    }
}

impl<R: Searchable> FilterState<R> {
    pub(in crate::ui::widgets) fn render_input(
        &self,
        input: &TextInput,
        width: usize,
        screen: Rect,
    ) -> Line<'static> {
        if width == 0 {
            return Line::default();
        }
        let (before, after) = input.parts();
        let (left, right) = input.render_parts(width);
        let cursor = before.len();
        let styled = syntax::<R>(input.text(), self.error);
        let mut line = Line::default();
        let start = if left == before {
            0
        } else {
            if !left.is_empty() {
                line.push_span("…".fg(theme::MUTED));
            }
            cursor - left.strip_prefix('…').unwrap_or("").len()
        };
        append_range(&mut line, &styled, start..cursor);
        line.push_span(if self.error.is_some() {
            "▏".light_red()
        } else {
            "▏".fg(theme::TEXT)
        });

        let mut keys = "";
        if !popup(screen) && !self.rejected {
            let choices = &self.choices;
            if let Some(choice) = choices.get(self.suggestion)
                && line.width() + Span::raw(&right).width() + choice.suffix.len() <= width
            {
                line.push_span(Span::raw(choice.suffix.clone()).fg(palette().secondary));
                keys = if choices.len() > 1 {
                    "  Tab ↑↓"
                } else {
                    "  Tab"
                };
            }
        }
        let visible = if right == after {
            after
        } else {
            right.strip_suffix('…').unwrap_or("")
        };
        append_range(&mut line, &styled, cursor..cursor + visible.len());
        if right != after && !right.is_empty() {
            line.push_span("…".fg(theme::MUTED));
        }
        let hint = if self.rejected {
            Span::raw(format!("  {}", tr("filter.invalid"))).light_red()
        } else {
            keys.fg(theme::MUTED)
        };
        if line.width() + hint.width() <= width {
            line.push_span(hint);
        }
        line
    }

    pub(in crate::ui::widgets) fn completion_hint(&self, screen: Rect) -> Option<Hint> {
        (popup(screen) && !self.choices.is_empty()).then(|| {
            (
                format!("↑↓ {}/{}  Tab", self.suggestion + 1, self.choices.len()),
                tr("filter.complete"),
                Control::Suggestion(self.suggestion),
            )
        })
    }

    pub(in crate::ui::widgets) fn draw_suggestions(
        &self,
        frame: &mut Frame<'_>,
        shortcuts: &mut Shortcuts,
    ) {
        let screen = frame.area();
        let choices = &self.choices;
        let count = choices.len().min(MAX_ROWS);
        if !popup(screen) || count == 0 {
            return;
        }
        let anchor = shortcuts.editor_area;
        let height = count as u16;
        let y = if layout::desktop(screen) {
            anchor.bottom()
        } else {
            anchor.y - height
        };
        let area = Rect::new(
            anchor.x,
            y,
            anchor.width.clamp(30, 50).min(screen.width),
            height,
        );
        frame.render_widget(Clear, area);
        let colors = palette();
        let start = self
            .suggestion
            .saturating_sub(count / 2)
            .min(choices.len() - count);
        for (row, choice) in choices.iter().skip(start).take(count).enumerate() {
            let index = start + row;
            let selected = index == self.suggestion;
            let rect = Rect::new(area.x, y + row as u16, area.width, 1);
            let marker = if selected {
                theme::SELECTION_MARKER
            } else {
                "  "
            };
            let mut line = Line::from(marker.fg(colors.accent));
            line.spans.extend(syntax::<R>(&choice.syntax, None).spans);
            let label = Span::raw(tr(choice.label)).fg(theme::MUTED);
            let gap = usize::from(area.width).saturating_sub(line.width() + label.width() + 2);
            if gap >= 2 {
                line.push_span(" ".repeat(gap));
                line.push_span(label);
            }
            frame.render_widget(
                Paragraph::new(line).bg(if selected {
                    colors.selection
                } else {
                    colors.panel
                }),
                rect,
            );
            shortcuts.suggestion(rect, index);
        }
    }
}

#[test]
fn narrow_editor_preserves_coloring_and_cursor_while_scrolling() {
    use crate::{
        core::ProcessRow,
        ui::{FilterAction::*, TextEdit},
    };
    use ratatui::style::Color;
    let mut filter = FilterState::<ProcessRow>::default();
    filter.set(r#"name contains "中文 AND 📁 (目录)" && cpu>=10%"#.into());
    filter.update(Begin);
    let screen = Rect::new(0, 0, 100, 24);
    let line = filter.render_input(filter.draft.as_ref().unwrap(), 13, screen);
    assert!(
        line.spans
            .iter()
            .any(|span| span.content == "cpu" && span.style.fg == Some(palette().accent))
    );
    for _ in 0..40 {
        let input = filter.draft.as_ref().unwrap();
        for width in [1, 2, 5, 12, 25, 60] {
            let line = filter.render_input(input, width, screen);
            assert_eq!(line.to_string(), input.render(width));
            assert!(line.width() <= width);
        }
        filter.update(Edit(TextEdit::Left));
    }
    filter.update(Edit(TextEdit::End));
    filter.update(Edit(TextEdit::Insert('"')));
    assert!(!filter.update(Apply));
    let line = filter.render_input(filter.draft.as_ref().unwrap(), 100, screen);
    assert!(
        line.spans
            .iter()
            .any(|span| span.style.fg == Some(Color::LightRed))
    );
    assert!(line.to_string().contains(tr("filter.invalid")));
}
