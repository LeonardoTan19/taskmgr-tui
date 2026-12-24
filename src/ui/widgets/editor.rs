//! Clip at grapheme boundaries, keeping the input cursor or the start of a label.
use ratatui::{style::Style, text::Span};

pub fn tail(text: String, width: usize) -> String {
    let span = Span::raw(&text);
    let mut remaining = span.width();
    if remaining <= width {
        return text;
    }
    if width == 0 {
        return String::new();
    }
    let mut start = 0;
    for g in span.styled_graphemes(Style::default()) {
        if remaining < width {
            break;
        }
        remaining = remaining.saturating_sub(Span::raw(g.symbol).width());
        start += g.symbol.len();
    }
    format!("…{}", &text[start..])
}

pub fn label(text: String, width: usize) -> String {
    let span = Span::raw(&text);
    if span.width() <= width {
        return text;
    }
    if width == 0 {
        return String::new();
    }
    let mut used = 0;
    let mut result = String::new();
    for g in span.styled_graphemes(Style::default()) {
        used += Span::raw(g.symbol).width();
        if used >= width {
            break;
        }
        result.push_str(g.symbol);
    }
    result.push('…');
    result
}

#[test]
fn clipping_keeps_whole_graphemes() {
    assert_eq!(tail("abc中é▏".into(), 5), "…中é▏");
    assert_eq!(label("中文标题".into(), 5), "中文…");
    assert_eq!(tail("中文".into(), 0), "");
}
