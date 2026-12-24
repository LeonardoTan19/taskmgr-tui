//! Clip at grapheme boundaries, keeping the input cursor or the start of a label.
use ratatui::{style::Style, text::Span};

pub enum Keep {
    Start,
    End,
}

pub fn clip(text: String, width: usize, keep: Keep) -> String {
    if width == 0 {
        return String::new();
    }
    let span = Span::raw(&text);
    let total = span.width();
    if total <= width {
        return text;
    }

    // Reserve one cell for the ellipsis. Drop a whole grapheme at the cut.
    let limit = match keep {
        Keep::Start => width - 1,
        Keep::End => total - width,
    };
    let (mut cells, mut bytes) = (0, 0);
    for g in span.styled_graphemes(Style::default()) {
        cells += Span::raw(g.symbol).width();
        if cells > limit {
            return match keep {
                Keep::Start => format!("{}…", &text[..bytes]),
                Keep::End => format!("…{}", &text[bytes + g.symbol.len()..]),
            };
        }
        bytes += g.symbol.len();
    }
    text
}

#[test]
fn clipping_keeps_whole_graphemes() {
    assert_eq!(clip("abc中é▏".into(), 5, Keep::End), "…中é▏");
    assert_eq!(clip("中文标题".into(), 5, Keep::Start), "中文…");
    assert_eq!(clip("中文".into(), 0, Keep::End), "");
}
