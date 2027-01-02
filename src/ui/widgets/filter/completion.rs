use super::FilterState;
use crate::query::{
    Query,
    field::{Field, Searchable, Unit},
    split_condition,
    syntax::{self, Kind},
};

pub(super) struct Choice {
    pub syntax: String,
    pub suffix: String,
    pub label: &'static str,
}

fn label(unit: Unit, op: &str) -> &'static str {
    match syntax::operator(op) {
        "!=" => "filter.not_equal",
        "!:" => "filter.excludes",
        "^=" => "filter.starts",
        "$=" => "filter.ends",
        ":" if unit == Unit::Text => "filter.contains",
        ">=" => "filter.minimum",
        "<=" => "filter.maximum",
        ">" => "filter.greater",
        "<" => "filter.less",
        _ => "filter.equals",
    }
}

fn remaining<'a>(candidate: &'a str, prefix: &str) -> Option<&'a str> {
    candidate
        .get(..prefix.len())?
        .eq_ignore_ascii_case(prefix)
        .then(|| &candidate[prefix.len()..])
}

fn logic(before: &str, partial: &str) -> Vec<Choice> {
    let gap = if partial.is_empty() && !before.ends_with(char::is_whitespace) {
        " "
    } else {
        ""
    };
    [
        ("AND", "filter.and"),
        ("OR", "filter.or"),
        ("&&", "filter.and"),
        ("||", "filter.or"),
    ]
    .into_iter()
    .filter_map(|(op, key)| {
        Some(Choice {
            syntax: op.into(),
            suffix: format!("{gap}{} ", remaining(op, partial)?),
            label: key,
        })
    })
    .collect()
}

impl<R: Searchable> FilterState<R> {
    pub(super) fn suggestions(&self) -> Vec<Choice> {
        let Some(input) = &self.draft else {
            return vec![];
        };
        let (before, after) = input.parts();
        if !after.chars().all(|c| c == ')') {
            return vec![];
        }
        let Ok(tokens) = syntax::tokens(before) else {
            return vec![];
        };
        let text = match tokens.last() {
            Some(t) if t.kind == Kind::Atom => &before[t.start..],
            Some(t) if t.kind == Kind::Close => return logic(before, ""),
            _ => "",
        };
        let condition = split_condition(text);
        let mut choices = self.fields(text, condition);
        if text.is_empty() {
            let gap = if before.ends_with(|c: char| c.is_ascii_alphabetic()) {
                " "
            } else {
                ""
            };
            for (op, key) in [
                ("NOT ", "filter.not"),
                ("!", "filter.not"),
                ("(", "filter.group"),
            ] {
                choices.push(Choice {
                    syntax: op.into(),
                    suffix: op.into(),
                    label: key,
                });
            }
            for choice in &mut choices {
                choice.suffix.insert_str(0, gap);
            }
            return choices;
        }
        if let Some(suffix) = remaining("NOT", text) {
            choices.push(Choice {
                syntax: "NOT".into(),
                suffix: format!("{suffix} "),
                label: "filter.not",
            });
        }
        if let Some((atom, partial)) = text.rsplit_once(char::is_whitespace)
            && !partial.is_empty()
            && !atom.trim().is_empty()
            && Query::<R>::error(atom).is_none()
        {
            let ops = logic(before, partial);
            if !ops.is_empty() {
                return ops;
            }
        }
        let keyword =
            choices.is_empty() && (text.ends_with(char::is_whitespace) || text.ends_with('"'));
        if (keyword || condition.is_some()) && Query::<R>::error(text).is_none() {
            choices.extend(logic(before, ""));
        }
        choices
    }

    fn fields(&self, text: &str, condition: Option<(&str, &str, &str)>) -> Vec<Choice> {
        let prefix = condition.map_or_else(
            || {
                text.split(|c: char| c.is_whitespace() || "!^$".contains(c))
                    .next()
                    .unwrap_or("")
            },
            |(name, _, _)| name,
        );
        let mut fields = self
            .suggestion_fields
            .unwrap_or(R::FIELDS)
            .iter()
            .chain(R::NAMED_ONLY);
        if let Some((name, op, value)) = condition {
            let Some(field) = fields.find(|field| field.matches_name(name)) else {
                return vec![];
            };
            if !value.is_empty() && !text.ends_with(value) {
                return vec![];
            }
            let Some(symbol) = field.resolve(op) else {
                return vec![];
            };
            let mut values = self.values(name, field, symbol, value);
            if op.ends_with(char::is_alphabetic) && text.ends_with(op) {
                for choice in &mut values {
                    choice.suffix.insert(0, ' ');
                }
            }
            return values;
        }

        // Show one default per field until the prefix identifies a single field.
        let fields: Vec<_> = fields
            .filter_map(|field| {
                let name = std::iter::once(field.name)
                    .chain(field.aliases.iter().copied())
                    .find(|name| {
                        if text == prefix {
                            remaining(name, prefix).is_some()
                        } else {
                            name.eq_ignore_ascii_case(prefix)
                        }
                    })?;
                Some((name, field))
            })
            .collect();
        let mut choices = Vec::new();
        for &(name, field) in &fields {
            let unit = field.unit();
            let ops = field.operators();
            let ops = if fields.len() == 1 { ops } else { &ops[..1] };
            for &op in ops {
                let syntax = if op.starts_with(char::is_alphabetic) {
                    format!("{name} {op} ")
                } else {
                    format!("{name}{op}")
                };
                let Some(suffix) = remaining(&syntax, text).filter(|s| !s.is_empty()) else {
                    continue;
                };
                choices.push(Choice {
                    suffix: suffix.into(),
                    syntax,
                    label: label(unit, op),
                });
            }
        }
        choices
    }

    fn values(&self, name: &str, field: &Field<R>, op: &str, value: &str) -> Vec<Choice> {
        let unit = field.unit();
        let mut choices = Vec::new();
        if matches!(op, "<" | ">")
            && value.is_empty()
            && self
                .draft
                .as_ref()
                .is_some_and(|input| input.parts().0.ends_with(op))
        {
            let extended = if op == "<" { "<=" } else { ">=" };
            choices.push(Choice {
                syntax: format!("{name}{extended}"),
                suffix: "=".into(),
                label: label(unit, extended),
            });
        }
        let (base, partial, options): (&str, &str, &[&str]) = match unit {
            Unit::Bytes if !value.is_empty() => {
                let n = value.bytes().take_while(u8::is_ascii_digit).count();
                if n == 0 {
                    return choices;
                }
                (
                    &value[..n],
                    value[n..].trim_start(),
                    &["MiB", "GiB", "KiB", "TiB", "B", "PiB", "EiB"],
                )
            }
            Unit::Percent if value.parse::<f32>().is_ok_and(f32::is_finite) => (value, "", &["%"]),
            _ => ("", value, field.candidates),
        };
        for &option in options {
            if let Some(suffix) = remaining(option, partial).filter(|s| !s.is_empty())
                && (unit != Unit::Bytes
                    || crate::query::parse_bytes(&format!("{base}{option}")).is_some())
            {
                let suffix = if option.starts_with(partial) {
                    suffix.to_owned()
                } else if partial.bytes().all(|b| b.is_ascii_uppercase()) {
                    suffix.to_ascii_uppercase()
                } else {
                    suffix.to_ascii_lowercase()
                };
                choices.push(Choice {
                    syntax: format!("{name}{op}{base}{partial}{suffix}"),
                    suffix,
                    label: label(unit, op),
                });
            }
        }
        choices
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        core::{EndpointRow, Entry, ProcessRow},
        ui::FilterAction::*,
    };

    fn complete<R: Searchable>(text: &str) -> String {
        let mut state = FilterState::<R>::default();
        state.set(text.into());
        state.update(Begin);
        state.update(Complete);
        state.draft.unwrap().into_text()
    }

    #[test]
    fn metadata_drives_aliases_operators_and_candidates() {
        use crate::query::field::Accessor;
        struct Sample;
        impl Searchable for Sample {
            const FIELDS: &'static [Field<Self>] =
                &[
                    Field::<Self>::new("region", Accessor::Text(|_| Some("west".into())))
                        .aliases(&["zone"])
                        .candidates(&["west", "east"]),
                ];
        }
        assert_eq!(complete::<Sample>("zo"), "zone:");
        assert_eq!(complete::<Sample>("ZONE con"), "ZONE contains ");
        assert_eq!(complete::<Sample>("zone=w"), "zone=west");
        assert!(Query::new("zone=west").matches(&Sample));
        assert!(Query::<Sample>::error("zone>west").is_some());
        assert_eq!(complete::<ProcessRow>("mem>=2"), "mem>=2MiB");
        assert_eq!(complete::<EndpointRow>("proto con"), "proto contains ");
        assert_eq!(complete::<EndpointRow>("proto=u"), "proto=udp");
        assert_eq!(complete::<Entry>("state=d"), "state=disabled");

        let mut services = FilterState::<Entry> {
            suggestion_fields: Some(Entry::SERVICE_FIELDS),
            ..Default::default()
        };
        services.set("state=r".into());
        services.update(Begin);
        services.update(Complete);
        assert_eq!(services.draft.unwrap().into_text(), "state=running");
    }

    #[test]
    fn suggestions_follow_units_and_operators() {
        assert_eq!(complete::<ProcessRow>("cpu<"), "cpu<=");
        assert_eq!(complete::<ProcessRow>("cpu>12.5"), "cpu>12.5%");
        assert_eq!(complete::<ProcessRow>("memory>=512"), "memory>=512MiB");
        assert_eq!(complete::<ProcessRow>("disk: 1 G"), "disk: 1 GiB");
        assert_eq!(complete::<ProcessRow>("disk>16E"), "disk>16E");
        assert_eq!(complete::<ProcessRow>("name>"), "name>");
        assert_eq!(complete::<EndpointRow>("protocol:u"), "protocol:udp");
        assert_eq!(complete::<EndpointRow>("state=L"), "state=LISTEN");
        assert_eq!(complete::<EndpointRow>("remote:[::1]"), "remote:[::1] AND ");
        assert_eq!(complete::<Entry>("status=d"), "status=disabled");
    }
}
