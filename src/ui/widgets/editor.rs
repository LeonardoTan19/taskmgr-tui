//! Clip at grapheme boundaries, keeping the input cursor or the start of a label.
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{style::Style, text::Span};
use unicode_segmentation::UnicodeSegmentation;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextEdit {
    Insert(char),
    Backspace,
    Delete,
    Left,
    Right,
    Home,
    End,
}

pub struct TextInput {
    text: String,
    // Byte offset at a grapheme boundary.
    cursor: usize,
}

impl<T: Into<String>> From<T> for TextInput {
    fn from(value: T) -> Self {
        let text = value.into();
        Self {
            cursor: text.len(),
            text,
        }
    }
}

impl TextEdit {
    pub fn from_key(key: KeyEvent) -> Option<Self> {
        if !(key.modifiers - KeyModifiers::SHIFT).is_empty() {
            return None;
        }
        Some(match key.code {
            KeyCode::Char(c) if !c.is_control() => Self::Insert(c),
            KeyCode::Backspace => Self::Backspace,
            KeyCode::Delete => Self::Delete,
            KeyCode::Left => Self::Left,
            KeyCode::Right => Self::Right,
            KeyCode::Home => Self::Home,
            KeyCode::End => Self::End,
            _ => return None,
        })
    }
}

impl TextInput {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn parts(&self) -> (&str, &str) {
        self.text.split_at(self.cursor)
    }

    pub fn into_text(self) -> String {
        self.text
    }

    pub fn edit(&mut self, action: TextEdit) {
        use TextEdit::*;
        let previous = || {
            self.text[..self.cursor]
                .grapheme_indices(true)
                .next_back()
                .map_or(0, |(i, _)| i)
        };
        let next = || {
            self.cursor
                + self.text[self.cursor..]
                    .graphemes(true)
                    .next()
                    .map_or(0, str::len)
        };
        match action {
            Home => self.cursor = 0,
            End => self.cursor = self.text.len(),
            Left => self.cursor = previous(),
            Right => self.cursor = next(),
            Insert(c) => {
                self.text.insert(self.cursor, c);
                self.cursor += c.len_utf8();
            }
            Backspace => {
                let start = previous();
                self.text.drain(start..self.cursor);
                self.cursor = start;
            }
            Delete => {
                self.text.drain(self.cursor..next());
            }
        }
        // Insertion or deletion can join the neighboring graphemes.
        if self.cursor < self.text.len() && matches!(action, Insert(_) | Backspace | Delete) {
            self.cursor = self
                .text
                .grapheme_indices(true)
                .map(|(i, _)| i)
                .find(|&i| i >= self.cursor)
                .unwrap_or(self.text.len());
        }
    }

    pub fn render(&self, width: usize) -> String {
        if width == 0 {
            return String::new();
        }
        let (before, after) = self.render_parts(width);
        format!("{before}▏{after}")
    }

    pub(super) fn render_parts(&self, width: usize) -> (String, String) {
        let (before, after) = self.parts();
        let remaining = width.saturating_sub(1);
        let right = Span::raw(after).width().min(remaining / 2);
        let before = clip(before.to_owned(), remaining - right, Keep::End);
        let after = clip(
            after.to_owned(),
            remaining - Span::raw(&before).width(),
            Keep::Start,
        );
        (before, after)
    }
}

#[test]
fn editing_preserves_graphemes_and_keeps_cursor_visible() {
    use TextEdit::*;
    let mut input = TextInput::from("中é👩‍💻尾");
    input.edit(Left);
    input.edit(Backspace);
    assert_eq!(input.render(20), "中é▏尾");
    input.edit(Left);
    input.edit(Delete);
    input.edit(Insert('文'));
    assert_eq!(input.render(20), "中文▏尾");
    for width in 1..9 {
        let visible = input.render(width);
        assert!(visible.contains('▏'));
        assert!(Span::raw(visible).width() <= width);
    }
    input.edit(Home);
    input.edit(Backspace);
    assert_eq!(input.render(4), "▏中…");
    input.edit(End);
    input.edit(Delete);
    assert_eq!(input.render(4), "…尾▏");
}
