use crate::common::{DEFAULT_LOCALE, LOCALES};
use std::{
    borrow::Cow,
    cell::Cell,
    collections::HashSet,
    sync::{LazyLock, Mutex},
};

// UI-thread locale; per-thread so parallel tests stay isolated.
thread_local! {static LANGUAGE:Cell<&'static str>=const{Cell::new(DEFAULT_LOCALE)};}
pub fn locale() -> &'static str {
    LANGUAGE.get()
}
pub fn select(tag: &str) {
    let env;
    let tag = if tag == "auto" {
        env = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .into_iter()
            .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
            .unwrap_or_default();
        env.as_str()
    } else {
        tag
    };
    let lang = resolve(tag);
    LANGUAGE.set(lang);
    #[cfg(not(test))]
    rust_i18n::set_locale(lang);
}

// Accepts env-style tags such as `zh_CN.UTF-8`; falls back by language prefix.
fn resolve(tag: &str) -> &'static str {
    let normalized = tag.split('.').next().unwrap_or_default().replace('_', "-");
    let mut candidate = normalized.as_str();
    loop {
        if let Some(&(locale, _)) = LOCALES
            .iter()
            .find(|(locale, _)| locale.eq_ignore_ascii_case(candidate))
        {
            return locale;
        }
        match candidate.rsplit_once('-') {
            Some((prefix, _)) => candidate = prefix,
            None => break,
        }
    }
    if !candidate.is_empty()
        && let Some(&(locale, _)) = LOCALES.iter().find(|(locale, _)| {
            locale
                .split('-')
                .next()
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(candidate))
        })
    {
        return locale;
    }
    DEFAULT_LOCALE
}

pub fn next_locale() -> &'static str {
    let current = locale();
    let index = LOCALES
        .iter()
        .position(|(tag, _)| *tag == current)
        .unwrap_or(0);
    LOCALES[(index + 1) % LOCALES.len()].0
}

pub fn language_name(tag: &str) -> &'static str {
    LOCALES
        .iter()
        .find_map(|(locale, name)| (*locale == tag).then_some(*name))
        .unwrap_or(DEFAULT_LOCALE)
}

pub fn tr(key: &'static str) -> &'static str {
    if let Some(Cow::Borrowed(text)) = crate::_rust_i18n_try_translate(locale(), key) {
        return text;
    }
    missing(key);
    key
}

/// Dynamic-key lookup for keys built at runtime, such as settings field paths.
pub fn tr_owned(key: &str) -> Option<String> {
    let text = crate::_rust_i18n_try_translate(locale(), key).map(Cow::into_owned);
    if text.is_none() {
        missing(key);
    }
    text
}

fn missing(key: &str) {
    static MISSES: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
    if MISSES.lock().unwrap().insert(key.to_owned()) {
        tracing::warn!(key, "missing translation")
    }
}

macro_rules! msg {
    ($key:literal, $($arg:ident=$value:expr),+ $(,)?)=>{
        rust_i18n::t!($key,locale=crate::i18n::locale(),$($arg=$value),+).into_owned()
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::LANGUAGE_CHOICES;
    use crate::ui::{PageCtx, Pages, Tab};
    use ratatui::{Terminal, backend::TestBackend};
    use std::collections::BTreeMap;

    fn locale_tables() -> BTreeMap<String, toml::Table> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/locales");
        let mut tables = BTreeMap::new();
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|e| e.to_str()) != Some("toml") {
                continue;
            }
            let tag = path.file_stem().unwrap().to_str().unwrap().to_owned();
            let table = std::fs::read_to_string(&path)
                .unwrap()
                .parse::<toml::Table>()
                .unwrap();
            tables.insert(tag, table);
        }
        tables
    }

    #[test]
    fn locale_registry_matches_files_and_choices() {
        let tags: Vec<_> = locale_tables().into_keys().collect();
        let registered: Vec<_> = LOCALES.iter().map(|(tag, _)| (*tag).to_owned()).collect();
        let mut registered_sorted = registered.clone();
        registered_sorted.sort();
        assert_eq!(tags, registered_sorted);
        assert!(registered_sorted.iter().any(|tag| tag == DEFAULT_LOCALE));
        let compiled: Vec<_> = crate::_rust_i18n_available_locales()
            .into_iter()
            .map(|locale| locale.into_owned())
            .collect();
        assert_eq!(tags, compiled);
        let mut choices: Vec<_> = LANGUAGE_CHOICES
            .iter()
            .copied()
            .filter(|tag| *tag != "auto")
            .map(str::to_owned)
            .collect();
        choices.sort();
        assert_eq!(choices, registered_sorted);
        assert_eq!(LANGUAGE_CHOICES.len(), registered.len() + 1);
    }

    #[test]
    fn translations_have_the_same_keys_and_placeholders() {
        fn fields(text: &str) -> Vec<String> {
            let mut names: Vec<_> = text
                .split("%{")
                .skip(1)
                .map(|p| p.split_once('}').unwrap().0.to_owned())
                .collect();
            names.sort();
            names
        }
        let tables = locale_tables();
        let baseline = tables.get(DEFAULT_LOCALE).unwrap();
        for (locale, table) in &tables {
            let keys: Vec<_> = table.keys().collect();
            let baseline_keys: Vec<_> = baseline.keys().collect();
            assert_eq!(keys, baseline_keys, "{locale}");
            for (key, value) in table {
                let text = value.as_str().unwrap();
                assert!(!text.is_empty(), "{locale} {key}");
                assert_eq!(
                    fields(text),
                    fields(baseline[key].as_str().unwrap()),
                    "{locale} {key}"
                );
                assert_eq!(
                    crate::_rust_i18n_try_translate(locale, key).as_deref(),
                    Some(text),
                    "{locale} {key}"
                );
            }
        }
    }

    #[test]
    fn settings_fields_cover_every_config_path_in_every_locale() {
        let defaults: toml::Table = include_str!("config/default.toml").parse().unwrap();
        let mut paths = Vec::new();
        fn walk(table: &toml::Table, prefix: &str, paths: &mut Vec<String>) {
            for (key, value) in table {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                match value {
                    toml::Value::Table(child) => {
                        paths.push(path.clone());
                        walk(child, &path, paths);
                    }
                    _ => paths.push(path),
                }
            }
        }
        walk(&defaults, "", &mut paths);
        for (locale, table) in locale_tables() {
            for path in &paths {
                let key = format!("settings.fields.{path}");
                assert!(table.contains_key(&key), "{locale} missing {key}");
            }
        }
    }

    #[test]
    fn default_locale_matches_the_fallback() {
        assert_eq!(DEFAULT_LOCALE, "en-US");
        assert_eq!(locale(), DEFAULT_LOCALE);
    }

    #[test]
    fn dynamic_lookup_uses_the_current_locale_and_reports_missing_keys() {
        select("zh-CN");
        assert_eq!(
            tr_owned("settings.fields.ui.language").as_deref(),
            Some("界面语言")
        );
        assert_eq!(tr_owned("missing.dynamic.key"), None);
        select(DEFAULT_LOCALE);
    }

    #[test]
    fn locale_resolution_handles_env_style_tags_and_regions() {
        assert_eq!(resolve("zh_CN.UTF-8"), "zh-CN");
        assert_eq!(resolve("zh-HK"), "zh-CN");
        assert_eq!(resolve("zh"), "zh-CN");
        assert_eq!(resolve("en_US.UTF-8"), "en-US");
        assert_eq!(resolve("C"), DEFAULT_LOCALE);
        assert_eq!(resolve(""), DEFAULT_LOCALE);
        assert_eq!(resolve("fr-CA"), DEFAULT_LOCALE);
    }

    #[test]
    fn next_locale_cycles_every_registered_locale() {
        for (start, _) in LOCALES {
            select(start);
            let mut visited = vec![locale()];
            while visited.len() < LOCALES.len() {
                let next = next_locale();
                select(next);
                visited.push(locale());
            }
            assert_eq!(next_locale(), *start);
            let mut expected: Vec<_> = LOCALES.iter().map(|(tag, _)| *tag).collect();
            expected.sort();
            visited.sort();
            assert_eq!(visited, expected);
        }
        select(DEFAULT_LOCALE);
    }

    #[test]
    fn redraw_all_pages_in_every_locale_without_missing_placeholders() {
        let snapshot = crate::collect::Snapshot::default();
        let ctx = PageCtx {
            snapshot: &snapshot,
            readonly: true,
            message: None,
            confirm: None,
            termination: "",
        };
        let mut pages = Pages::default();
        let mut terminal = Terminal::new(TestBackend::new(120, 16)).unwrap();
        for (tag, _) in LOCALES {
            select(tag);
            let tabs = [
                tr("tab.processes"),
                tr("tab.performance"),
                tr("tab.services"),
                tr("tab.startup"),
                tr("tab.sessions"),
                tr("tab.network"),
            ];
            let contents = [
                tr("process.loading"),
                tr("perf.title"),
                tr("column.description"),
                tr("column.source"),
                tr("column.terminal"),
                tr("column.local"),
            ];
            for (tab, content) in Tab::ORDER.into_iter().zip(contents) {
                pages.active = tab;
                terminal.draw(|frame| pages.draw(frame, &ctx)).unwrap();
                let text = terminal.backend().to_string();
                assert!(
                    tabs.iter().all(|label| text.contains(label.trim()))
                        && text.contains(content.trim()),
                    "{tag} {tab:?}: {text}"
                );
                assert!(!text.contains("%{"), "{tag} {tab:?}: {text}");
            }
        }
        select(DEFAULT_LOCALE);
    }
}
