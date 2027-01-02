//! Token boundaries are shared by the compiler and the interactive editor.
use super::{
    Query, Searchable,
    field::{Field, Unit},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Atom,
    And,
    Or,
    Not,
    Open,
    Close,
}

#[derive(Clone, Copy)]
pub(crate) struct Token<'a> {
    pub kind: Kind,
    pub start: usize,
    pub text: &'a str,
}

fn word(text: &str, op: &str) -> bool {
    text.get(..op.len())
        .is_some_and(|s| s.eq_ignore_ascii_case(op))
        && text[op.len()..]
            .chars()
            .next()
            .is_none_or(|c| c.is_whitespace() || matches!(c, '(' | ')' | '"'))
}

pub(crate) fn split_condition(text: &str) -> Option<(&str, &str, &str)> {
    let split = text.find(|c: char| c.is_whitespace() || ":=<>!^$".contains(c))?;
    let rest = text[split..].trim_start();
    let len = ["!=", "!:", "^=", "$=", ">=", "<=", ">", "<", "=", ":"]
        .into_iter()
        .find(|op| rest.starts_with(op))
        .map(str::len)
        .or_else(|| {
            ["contains", "startsWith", "endsWith"]
                .into_iter()
                .find(|op| word(rest, op))
                .map(str::len)
        })
        .or_else(|| {
            if !word(rest, "not") {
                return None;
            }
            let next = rest[3..].trim_start();
            word(next, "contains").then(|| rest.len() - next.len() + 8)
        })?;
    Some((&text[..split], &rest[..len], rest[len..].trim()))
}

/// The first operator is the default completion for this field type.
impl Unit {
    pub(crate) fn operators(self) -> &'static [&'static str] {
        match self {
            Self::Text => &[
                ":",
                "=",
                "!:",
                "!=",
                "^=",
                "$=",
                "contains",
                "not contains",
                "startsWith",
                "endsWith",
            ],
            Self::Identifier => &["=", ":", "!="],
            Self::Percent | Self::Bytes => &[">=", ">", "<=", "<", ":", "!=", "="],
        }
    }
}

impl<R> Field<R> {
    pub(crate) fn resolve(&self, raw: &str) -> Option<&'static str> {
        if self.unit() != Unit::Text && raw.starts_with(char::is_alphabetic) {
            return None;
        }
        let symbol = operator(raw);
        self.operators().iter().copied().find(|&op| op == symbol)
    }
}

pub(crate) fn operator(op: &str) -> &str {
    match op {
        _ if word(op, "not") => "!:",
        _ if op.eq_ignore_ascii_case("contains") => ":",
        _ if op.eq_ignore_ascii_case("startsWith") => "^=",
        _ if op.eq_ignore_ascii_case("endsWith") => "$=",
        _ => op,
    }
}

// Quoted values can contain operators, parentheses and escaped quotes.
pub(crate) fn tokens(text: &str) -> Result<Vec<Token<'_>>, usize> {
    use Kind::*;
    let mut result = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    let atom = |a: usize, b: usize| {
        let raw = &text[a..b];
        let s = raw.trim_start();
        Token {
            kind: Atom,
            start: b - s.len(),
            text: s.trim_end(),
        }
    };
    while let Some((i, c)) = chars.next() {
        let rest = &text[i..];
        let boundary = i == start
            || text[..i].ends_with(char::is_whitespace)
            || text[..i].ends_with([')', '"']);
        let (kind, len) = match c {
            '"' => {
                loop {
                    match chars.next() {
                        Some((_, '"')) => break,
                        Some((_, '\\')) => {
                            chars.next();
                        }
                        None => return Err(i),
                        _ => {}
                    }
                }
                continue;
            }
            '(' => (Open, 1),
            ')' => (Close, 1),
            '&' if rest.starts_with("&&") => (And, 2),
            '|' if rest.starts_with("||") => (Or, 2),
            '!' if text[start..i].trim().is_empty() => (Not, 1),
            'a' | 'A' if boundary && word(rest, "and") => (And, 3),
            'o' | 'O' if boundary && word(rest, "or") => (Or, 2),
            'n' | 'N' if boundary && word(rest, "not") && text[start..i].trim().is_empty() => {
                (Not, 3)
            }
            _ => continue,
        };
        let before = atom(start, i);
        if !before.text.is_empty() {
            result.push(before);
        }
        start = i + len;
        result.push(Token {
            kind,
            start: i,
            text: &text[i..start],
        });
        while chars.peek().is_some_and(|(pos, _)| *pos < start) {
            chars.next();
        }
    }
    let last = atom(start, text.len());
    if !last.text.is_empty() {
        result.push(last);
    }
    Ok(result)
}

pub(super) fn unquote(text: &str) -> Option<String> {
    if !text.contains('"') {
        return Some(text.into());
    }
    let mut chars = text
        .strip_prefix('"')?
        .strip_suffix('"')?
        .chars()
        .peekable();
    let mut result = String::new();
    while let Some(c) = chars.next() {
        if c == '"' {
            return None;
        }
        if c == '\\' && matches!(chars.peek(), Some('"' | '\\')) {
            result.push(chars.next()?);
        } else {
            result.push(c);
        }
    }
    Some(result)
}

struct Parser<'a, F> {
    rest: &'a [Token<'a>],
    end: usize,
    atom: F,
}

impl<F> Parser<'_, F> {
    fn take(&mut self, kind: Kind) -> bool {
        if self.rest.first().is_some_and(|t| t.kind == kind) {
            self.rest = &self.rest[1..];
            true
        } else {
            false
        }
    }

    fn expression<R: Searchable>(&mut self, depth: usize) -> Result<Query<R>, usize>
    where
        F: Fn(&str) -> Option<Query<R>>,
    {
        use Kind::*;
        let mut alternatives = Vec::new();
        loop {
            let mut terms = Vec::new();
            loop {
                let mut negate = false;
                while self.take(Not) {
                    negate = !negate;
                }
                let token = *self.rest.first().ok_or(self.end)?;
                let mut term = if self.take(Open) {
                    if depth >= 48 {
                        return Err(token.start);
                    }
                    let inner = self.expression(depth + 1)?;
                    if !self.take(Close) {
                        return Err(token.start);
                    }
                    inner
                } else if self.take(Atom) {
                    (self.atom)(token.text).ok_or(token.start)?
                } else {
                    return Err(token.start);
                };
                if negate {
                    term = term.negated();
                }
                terms.push(term);
                if !self.take(And) {
                    break;
                }
            }
            alternatives.push(if terms.len() == 1 {
                terms.pop().unwrap()
            } else {
                Query::all(terms)
            });
            if !self.take(Or) {
                break;
            }
        }
        Ok(if alternatives.len() == 1 {
            alternatives.pop().unwrap()
        } else {
            Query::any(alternatives)
        })
    }
}

pub(super) fn parse<R: Searchable>(
    text: &str,
    atom: impl Fn(&str) -> Option<Query<R>>,
) -> Result<Query<R>, usize> {
    let tokens = tokens(text)?;
    if tokens.is_empty() {
        return Ok(Query::default());
    }
    let mut parser = Parser {
        rest: &tokens,
        end: text.len(),
        atom,
    };
    let query = parser.expression(0)?;
    if let Some(token) = parser.rest.first() {
        return Err(token.start);
    }
    Ok(query)
}
