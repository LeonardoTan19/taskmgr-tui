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
    /// Repeated names search all corresponding values.
    const FIELDS: &'static [Field<Self>];

    /// Only searched with an explicit field name, never by a bare keyword.
    const NAMED_ONLY: &'static [Field<Self>] = &[];

    /// Additional searchable text, computed only for relevant keywords.
    fn extra_text(&self, _keyword: &str) -> Option<Cow<'_, str>> {
        None
    }
}

pub type Field<R> = (&'static str, Accessor<R>);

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

    pub fn unit(&self) -> Unit {
        match self {
            Self::Text(_) => Unit::Text,
            Self::Identifier(_) => Unit::Identifier,
            Self::Percent(_) => Unit::Percent,
            Self::Bytes(_) => Unit::Bytes,
        }
    }

    pub fn compare(&self, a: &R, b: &R, descending: bool) -> Ordering {
        fn order<T: PartialOrd>(a: Option<T>, b: Option<T>, descending: bool) -> Ordering {
            match (a, b) {
                (Some(a), Some(b)) => {
                    let cmp = a.partial_cmp(&b).unwrap_or(Ordering::Equal);
                    if descending { cmp.reverse() } else { cmp }
                }
                (a, b) => b.is_some().cmp(&a.is_some()),
            }
        }
        match self {
            Self::Text(get) => order(get(a), get(b), descending),
            Self::Identifier(get) => order(get(a), get(b), descending),
            Self::Percent(get) => order(get(a), get(b), descending),
            Self::Bytes(get) => order(get(a), get(b), descending),
        }
    }
}
