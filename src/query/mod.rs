//! Compile queries against any row that describes its searchable fields.
pub mod field;

use field::{Accessor, Field, Searchable};
use std::borrow::Cow;

pub(crate) mod syntax;
use std::sync::Arc;
pub(crate) use syntax::split_condition;

fn matches_text<R: Searchable>(row: &R, needle: &str, alias: Option<&Field<R>>) -> bool {
    R::FIELDS
        .iter()
        .chain(alias)
        .flat_map(Field::accessors)
        .any(|field| match field {
            Accessor::Text(get) => get(row).is_some_and(|v| contains(&v, needle)),
            Accessor::Identifier(get) => {
                needle.bytes().all(|b| b.is_ascii_digit())
                    && get(row).is_some_and(|v| v.to_string().contains(needle))
            }
            _ => false,
        })
        || row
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

// None means the field is missing, distinct from a non-matching value.
type FieldTest<R> = Box<dyn Fn(&R) -> Option<bool> + Send + Sync>;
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
        Self::compile(text, Some(Field::new(id, Accessor::Text(get))))
    }

    fn compile(text: &str, alias: Option<Field<R>>) -> Self {
        let alias = alias.map(Arc::new);
        Self::parse(text, alias.clone()).unwrap_or_else(|_| Self::keyword(text, alias))
    }

    fn keyword(text: &str, alias: Option<Arc<Field<R>>>) -> Self {
        let needle = text.to_lowercase();
        Self(Some(Box::new(move |row| {
            matches_text(row, &needle, alias.as_deref())
        })))
    }

    pub(crate) fn error(text: &str) -> Option<usize> {
        Self::parse(text, None).err()
    }

    fn parse(text: &str, alias: Option<Arc<Field<R>>>) -> Result<Self, usize> {
        syntax::parse(text, |atom| {
            if let Some((name, op, value)) = split_condition(atom) {
                let field = R::field(name);
                let id = field.map_or(name, |field| field.name);
                let localized = alias.as_deref().filter(|f| f.name.eq_ignore_ascii_case(id));
                if let Some(metadata) = field.or(localized) {
                    let op = metadata.resolve(op)?;
                    let value = syntax::unquote(value)?;
                    if value.is_empty() {
                        return None;
                    }
                    let tests: Vec<_> = field
                        .into_iter()
                        .chain(localized)
                        .flat_map(Field::accessors)
                        .filter_map(|field| field.compile(op, &value))
                        .collect();
                    tests.first()?;
                    let negative = op.starts_with('!');
                    // A match on either endpoint or any status alias rules out inequality.
                    return Some(Self(Some(Box::new(move |row| {
                        let mut results = tests.iter().filter_map(|test| test(row)).peekable();
                        results.peek().is_some() && results.any(|matched| matched) != negative
                    }))));
                }
            }
            Some(Self::keyword(&syntax::unquote(atom)?, alias.clone()))
        })
    }

    fn negated(self) -> Self {
        Self(Some(Box::new(move |row| !self.matches(row))))
    }

    pub fn all(parts: Vec<Self>) -> Self {
        Self(Some(Box::new(move |row| {
            parts.iter().all(|p| p.matches(row))
        })))
    }

    pub fn any(parts: Vec<Self>) -> Self {
        Self(Some(Box::new(move |row| {
            parts.iter().any(|p| p.matches(row))
        })))
    }

    pub fn matches(&self, row: &R) -> bool {
        self.0.as_ref().is_none_or(|test| test(row))
    }
}

impl<R: 'static> Accessor<R> {
    fn compile(&self, op: &'static str, value: &str) -> Option<FieldTest<R>> {
        match *self {
            Self::Text(get) => {
                let needle = value.to_lowercase();
                Some(Box::new(move |row| {
                    get(row).map(|s| match op {
                        ":" | "!:" => contains(&s, &needle),
                        "^=" => s.to_lowercase().starts_with(&needle),
                        "$=" => s.to_lowercase().ends_with(&needle),
                        _ => s.to_lowercase() == needle,
                    })
                }))
            }
            Self::Identifier(get) => Some(comparison(get, op, value.parse().ok()?)),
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
        }
    }
}

fn comparison<R: 'static, T: PartialOrd + Send + Sync + 'static>(
    get: fn(&R) -> Option<T>,
    op: &'static str,
    n: T,
) -> FieldTest<R> {
    Box::new(move |row| {
        get(row).map(|v| match op {
            ">" => v > n,
            ">=" => v >= n,
            "<" => v < n,
            "<=" => v <= n,
            _ => v == n,
        })
    })
}

pub(crate) fn parse_bytes(value: &str) -> Option<u64> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Entry, EntryStatus, ProcessRow, ServiceState};

    fn sample() -> Entry {
        Entry {
            name: "Éditeur AND (worker)".into(),
            detail: r#"C:\工具\file "a" || b"#.into(),
            change: None,
            status: EntryStatus::Service {
                state: ServiceState::Running,
                native: Some("active".into()),
            },
        }
    }

    #[test]
    fn boolean_precedence_grouping_and_quotes() {
        let row = sample();
        for (expr, expected) in [
            ("worker OR absent AND missing", true),
            ("(worker OR absent) AND missing", false),
            ("!(absent||missing)&&!!worker", true),
            ("not worker and missing OR active", true),
            ("NOT (name:worker OR status=stopped)", false),
            (r#"name contains "AND (worker)" && status!=stopped"#, true),
            (
                r#"name="Éditeur AND (worker)" and detail contains "\"a\" || b""#,
                true,
            ),
            (r#""AND (worker)" && detail^="C:\工具""#, true),
            ("name not contains WORKER", false),
            ("name NOT   CONTAINS worker", false),
            ("name!:guest && name!=worker", true),
            ("name startsWith éDI && detail ENDSWITH b", true),
            (r#"name^=é && name$="er)""#, true),
            ("status!=running", false),
            ("status!:act", false),
            ("status!=failed AND worker", true),
        ] {
            assert_eq!(Query::<Entry>::error(expr), None, "{expr}");
            assert_eq!(Query::new(expr).matches(&row), expected, "{expr}");
        }
        for (expr, expected) in [
            ("status!=运行中", false),
            ("STATE=运行中", true),
            ("state!=active", false),
            ("status=运行中 AND name:worker", true),
        ] {
            let q = Query::with_text_alias(expr, Entry::STATUS, |_| Some("运行中".into()));
            assert_eq!(q.matches(&row), expected);
        }
    }

    #[test]
    fn invalid_expressions_are_reported_without_panics() {
        for bad in [
            "()",
            "foo AND",
            "OR foo",
            "a && || b",
            "(abc",
            "abc)",
            "NOT",
            "name:\"abc",
            "cpu>=bad",
            "mem>=bad",
            "pid>3",
            "memory^=1",
            "pid contains 1",
            "cpu!:10",
            "memory>16EiB",
            "name:",
        ] {
            assert!(Query::<ProcessRow>::error(bad).is_some(), "{bad}");
        }
        let deep = format!("{}x{}", "(".repeat(1000), ")".repeat(1000));
        assert!(Query::<ProcessRow>::error(&deep).is_some());
        for good in [
            "[::1]:53",
            ":8080",
            "C:\\Windows",
            "pid!=7 && (memory>1KiB || cpu<2%)",
            "worker AND NOT user:root",
        ] {
            assert!(Query::<ProcessRow>::error(good).is_none(), "{good}");
        }
    }
}
