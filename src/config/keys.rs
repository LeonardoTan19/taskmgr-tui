use std::cell::RefCell;
use toml::Value;

#[derive(Debug, Default, Clone)]
pub struct Keys(Vec<(char, char)>);

impl Keys {
    pub fn parse(input: Option<&Value>, defaults: &Value) -> (Self, bool) {
        let Some(input) = input else {
            return (Self::default(), false);
        };
        let Some(table) = input.as_table() else {
            return (Self::default(), true);
        };
        let mut invalid = false;
        let mut pairs = Vec::new();
        for (name, value) in table {
            let Some(default) = defaults.get(name).and_then(Value::as_str) else {
                invalid = true;
                continue;
            };
            let Some(key) = value
                .as_str()
                .filter(|s| s.len() == 1 && s.as_bytes()[0].is_ascii_graphic())
            else {
                invalid = true;
                continue;
            };
            if default == key {
                continue;
            }
            if defaults
                .as_table()
                .unwrap()
                .values()
                .any(|v| v.as_str() == Some(key))
                || matches!(key, "y" | "Y" | "n" | "N")
                || table.values().filter(|v| v.as_str() == Some(key)).count() > 1
            {
                invalid = true;
                continue;
            }
            pairs.push((default.as_bytes()[0] as char, key.as_bytes()[0] as char));
        }
        (Self(pairs), invalid)
    }

    pub fn install(&self) {
        ACTIVE.with(|keys| keys.replace(self.clone()));
    }
}
thread_local! {static ACTIVE:RefCell<Keys>=RefCell::new(Keys::default());}

pub fn resolve(input: char) -> Option<char> {
    ACTIVE.with_borrow(|keys| {
        for &(default, key) in &keys.0 {
            if key == input {
                return Some(default);
            }
            if default == input {
                return None;
            }
        }
        Some(input)
    })
}

pub fn label(default: &str) -> String {
    ACTIVE.with_borrow(|keys| {
        keys.0
            .iter()
            .find(|(c, _)| default.len() == 1 && default.starts_with(*c))
            .map_or_else(|| default.to_owned(), |(_, key)| key.to_string())
    })
}
