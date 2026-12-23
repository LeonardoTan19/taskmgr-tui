//! Compile queries against any row that describes its searchable fields.
pub mod field;

use field::{Accessor, Field, Searchable};
use std::borrow::Cow;

fn matches_text<R: Searchable>(row: &R, needle: &str, alias: Option<&Field<R>>) -> bool {
    R::FIELDS.iter().chain(alias).any(|(_, field)| match field {
        Accessor::Text(get) => get(row).is_some_and(|v| contains(&v, needle)),
        Accessor::Identifier(get) => {
            needle.bytes().all(|b| b.is_ascii_digit())
                && get(row).is_some_and(|v| v.to_string().contains(needle))
        }
        _ => false,
    }) || row
        .extra_text(needle)
        .is_some_and(|text| contains(&text, needle))
}

fn contains(field: &str, needle: &str) -> bool {
    if field.is_ascii() {
        needle.is_empty()
            || field
                .as_bytes()
                .windows(needle.len())
                .any(|part| part.eq_ignore_ascii_case(needle.as_bytes()))
    } else {
        field.to_lowercase().contains(needle)
    }
}

type Predicate<R> = Box<dyn Fn(&R) -> bool + Send + Sync>;

/// A compiled predicate over a row. The caller owns any editing or display text.
pub struct Query<R>(Option<Predicate<R>>);

impl<R> Default for Query<R> {
    fn default() -> Self {
        Self(None)
    }
}

impl<R: Searchable> Query<R> {
    pub fn new(text: &str) -> Self {
        Self::compile(text, None)
    }

    /// Include an alternative text representation, such as a localized label.
    pub fn with_text_alias(
        text: &str,
        id: &'static str,
        get: fn(&R) -> Option<Cow<'_, str>>,
    ) -> Self {
        Self::compile(text, Some((id, Accessor::Text(get))))
    }

    fn compile(text: &str, alias: Option<Field<R>>) -> Self {
        if text.is_empty() {
            return Self::default();
        }
        let predicate = Self::condition(text, alias.as_ref()).unwrap_or_else(|| {
            let needle = text.to_lowercase();
            Box::new(move |row: &R| matches_text(row, &needle, alias.as_ref()))
        });
        Self(Some(predicate))
    }

    #[cfg(feature = "query")]
    pub fn all(parts: Vec<Self>) -> Self {
        Self(Some(Box::new(move |row| {
            parts.iter().all(|p| p.matches(row))
        })))
    }

    #[cfg(feature = "query")]
    pub fn any(parts: Vec<Self>) -> Self {
        Self(Some(Box::new(move |row| {
            parts.iter().any(|p| p.matches(row))
        })))
    }

    fn condition(text: &str, alias: Option<&Field<R>>) -> Option<Predicate<R>> {
        let split = text.find([':', '=', '<', '>'])?;
        let (name, rest) = text.split_at(split);
        let op = [">=", "<=", ">", "<", "=", ":"]
            .into_iter()
            .find(|op| rest.starts_with(op))?;
        let value = rest[op.len()..].trim();
        if value.is_empty() {
            return None;
        }
        let mut fields = R::FIELDS
            .iter()
            .chain(R::NAMED_ONLY)
            .chain(alias)
            .filter(|(id, _)| id.eq_ignore_ascii_case(name.trim()))
            .filter_map(|(_, field)| field.compile(op, value))
            .peekable();
        let first = fields.next()?;
        if fields.peek().is_none() {
            return Some(first);
        }
        let all: Vec<_> = std::iter::once(first).chain(fields).collect();
        Some(Box::new(move |row| all.iter().any(|test| test(row))))
    }

    pub fn matches(&self, row: &R) -> bool {
        self.0.as_ref().is_none_or(|test| test(row))
    }
}

impl<R: 'static> Accessor<R> {
    fn compile(&self, op: &'static str, value: &str) -> Option<Predicate<R>> {
        match *self {
            Self::Text(get) if matches!(op, ":" | "=") => {
                let needle = value.to_lowercase();
                Some(Box::new(move |row| {
                    get(row).is_some_and(|s| {
                        if op == ":" {
                            contains(&s, &needle)
                        } else {
                            s.to_lowercase() == needle
                        }
                    })
                }))
            }
            Self::Identifier(get) if matches!(op, ":" | "=") => {
                let id = value.parse().ok()?;
                Some(Box::new(move |row| get(row) == Some(id)))
            }
            Self::Percent(get) => {
                let n: f32 = value
                    .strip_suffix('%')
                    .unwrap_or(value)
                    .trim()
                    .parse()
                    .ok()?;
                n.is_finite().then(|| comparison(get, op, n))
            }
            Self::Bytes(get) => Some(comparison(get, op, parse_bytes(value)?)),
            _ => None,
        }
    }
}

fn comparison<R: 'static, T: PartialOrd + Send + Sync + 'static>(
    get: fn(&R) -> Option<T>,
    op: &'static str,
    n: T,
) -> Predicate<R> {
    Box::new(move |row| {
        get(row).is_some_and(|v| match op {
            ">" => v > n,
            ">=" => v >= n,
            "<" => v < n,
            "<=" => v <= n,
            _ => v == n,
        })
    })
}

fn parse_bytes(value: &str) -> Option<u64> {
    let split = value
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(value.len());
    let (amount, suffix) = value.split_at(split);
    let unit = suffix.trim().to_ascii_lowercase();
    let shift = match unit.as_str() {
        "" | "b" => 0,
        "kib" => 10,
        "mib" => 20,
        "gib" => 30,
        "tib" => 40,
        "pib" => 50,
        "eib" => 60,
        _ => return None,
    };
    amount.parse::<u64>().ok()?.checked_mul(1 << shift)
}
