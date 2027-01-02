//! Field descriptions shared by models, queries and presentation.
use std::{borrow::Cow, cmp::Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Text,
    Identifier,
    Percent,
    Bytes,
}

/// The accessor determines both the field's unit and its supported operations.
pub enum Accessor<R> {
    Text(fn(&R) -> Option<Cow<'_, str>>),
    Identifier(fn(&R) -> Option<u32>),
    Percent(fn(&R) -> Option<f32>),
    Bytes(fn(&R) -> Option<u64>),
}

pub trait Searchable: Sized + 'static {
    /// Fields included in bare keyword searches.
    const FIELDS: &'static [Field<Self>];

    /// Only searched with an explicit field name, never by a bare keyword.
    const NAMED_ONLY: &'static [Field<Self>] = &[];

    fn fields() -> impl Iterator<Item = &'static Field<Self>> {
        Self::FIELDS.iter().chain(Self::NAMED_ONLY)
    }

    fn field(name: &str) -> Option<&'static Field<Self>> {
        Self::fields().find(|field| field.matches_name(name))
    }

    /// Additional searchable text, computed only for relevant keywords.
    fn extra_text(&self, _keyword: &str) -> Option<Cow<'_, str>> {
        None
    }
}

/// One logical field. All spellings and alternate values share its metadata.
pub struct Field<R> {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub candidates: &'static [&'static str],
    pub(crate) accessor: Accessor<R>,
    alternate: Option<Accessor<R>>,
}

impl<R> Field<R> {
    pub const fn new(name: &'static str, accessor: Accessor<R>) -> Self {
        let candidates: &[&str] = match accessor.unit() {
            Unit::Bytes => &["1MiB", "512MiB", "1GiB"],
            Unit::Percent => &["10%", "25%", "50%", "90%"],
            _ => &[],
        };
        Self {
            name,
            accessor,
            candidates,
            aliases: &[],
            alternate: None,
        }
    }

    pub const fn aliases(mut self, aliases: &'static [&'static str]) -> Self {
        self.aliases = aliases;
        self
    }

    /// Suggestions only. Other valid values remain searchable.
    pub const fn candidates(mut self, candidates: &'static [&'static str]) -> Self {
        self.candidates = candidates;
        self
    }

    pub const fn also(mut self, alternate: Accessor<R>) -> Self {
        assert!(self.unit() as u8 == alternate.unit() as u8);
        self.alternate = Some(alternate);
        self
    }

    pub fn matches_name(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
            || self.aliases.iter().any(|s| s.eq_ignore_ascii_case(name))
    }

    pub const fn unit(&self) -> Unit {
        self.accessor.unit()
    }

    /// The first operator is the default completion.
    pub fn operators(&self) -> &'static [&'static str] {
        self.unit().operators()
    }

    pub(crate) fn accessors(&self) -> impl Iterator<Item = &Accessor<R>> {
        std::iter::once(&self.accessor).chain(&self.alternate)
    }
}

/// Typed field values allow consumers to format data without knowing how it is read.
pub enum Value<'a> {
    Text(Cow<'a, str>),
    Identifier(u32),
    Percent(f32),
    Bytes(u64),
}

impl<R> Accessor<R> {
    pub fn value<'a>(&self, row: &'a R) -> Option<Value<'a>> {
        match self {
            Self::Text(get) => get(row).map(Value::Text),
            Self::Identifier(get) => get(row).map(Value::Identifier),
            Self::Percent(get) => get(row).map(Value::Percent),
            Self::Bytes(get) => get(row).map(Value::Bytes),
        }
    }

    pub const fn unit(&self) -> Unit {
        match self {
            Self::Text(_) => Unit::Text,
            Self::Identifier(_) => Unit::Identifier,
            Self::Percent(_) => Unit::Percent,
            Self::Bytes(_) => Unit::Bytes,
        }
    }

    pub fn compare(&self, a: &R, b: &R, descending: bool) -> Ordering {
        match self {
            Self::Text(get) => order(get(a), get(b), descending),
            Self::Identifier(get) => order(get(a), get(b), descending),
            Self::Percent(get) => order(get(a), get(b), descending),
            Self::Bytes(get) => order(get(a), get(b), descending),
        }
    }
}

pub(crate) fn order<T: PartialOrd>(a: Option<T>, b: Option<T>, descending: bool) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => {
            let cmp = a.partial_cmp(&b).unwrap_or(Ordering::Equal);
            if descending { cmp.reverse() } else { cmp }
        }
        (a, b) => b.is_some().cmp(&a.is_some()),
    }
}
