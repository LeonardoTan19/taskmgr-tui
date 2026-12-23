use std::{
    borrow::Cow,
    cell::Cell,
    collections::HashSet,
    sync::{LazyLock, Mutex},
};

// Only the UI thread selects a locale. Explicit lookup also keeps rendering
// tests independent of the locale used by other test threads.
thread_local! {static LANGUAGE:Cell<&'static str>=const{Cell::new("zh-CN")};}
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
        &env
    } else {
        tag
    };
    let lang = if tag
        .split(['-', '_', '.'])
        .next()
        .is_some_and(|s| s.eq_ignore_ascii_case("zh"))
    {
        "zh-CN"
    } else {
        "en-US"
    };
    LANGUAGE.set(lang);
    #[cfg(not(test))]
    rust_i18n::set_locale(lang);
}

pub fn tr(key: &'static str) -> &'static str {
    static MISSES: LazyLock<Mutex<HashSet<&'static str>>> = LazyLock::new(Default::default);
    if let Some(Cow::Borrowed(text)) = crate::_rust_i18n_try_translate(locale(), key) {
        return text;
    }
    if MISSES.lock().unwrap().insert(key) {
        tracing::warn!(key, "missing translation")
    }
    key
}

macro_rules! msg {
    ($key:literal, $($arg:ident=$value:expr),+ $(,)?)=>{
        rust_i18n::t!($key,locale=crate::i18n::locale(),$($arg=$value),+).into_owned()
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{PageCtx, Pages, Tab};
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn translations_have_the_same_keys_and_placeholders() {
        fn fields(text: &str) -> Vec<&str> {
            let mut names: Vec<_> = text
                .split("%{")
                .skip(1)
                .map(|p| p.split_once('}').unwrap().0)
                .collect();
            names.sort();
            names
        }
        let zh = include_str!("locales/zh-CN.toml")
            .parse::<toml::Table>()
            .unwrap();
        let en = include_str!("locales/en-US.toml")
            .parse::<toml::Table>()
            .unwrap();
        assert_eq!(zh.len(), en.len());
        for (key, value) in &zh {
            assert_eq!(
                fields(value.as_str().unwrap()),
                fields(en[key].as_str().unwrap()),
                "{key}"
            );
            for (locale, dict) in [("zh-CN", &zh), ("en-US", &en)] {
                assert_eq!(
                    crate::_rust_i18n_try_translate(locale, key).as_deref(),
                    dict[key].as_str(),
                    "{key}"
                );
            }
        }
    }

    #[test]
    fn redraw_all_pages_with_the_same_snapshot_in_both_languages() {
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
        for (tag, tabs, contents) in [
            (
                "en-US",
                [
                    "Processes",
                    "Performance",
                    "Services",
                    "Startup",
                    "Sessions",
                    "Network",
                ],
                [
                    "Loading processes",
                    "Metrics / Devices",
                    "Description",
                    "Source",
                    "TTY/State",
                    "Local address:Port",
                ],
            ),
            (
                "zh_CN.UTF-8",
                ["进程", "性能", "服务", "启动项", "登录会话", "网络"],
                [
                    "正在采集进程",
                    "性能类别",
                    "说明",
                    "来源",
                    "终端/状态",
                    "本地地址:端口",
                ],
            ),
        ] {
            select(tag);
            for (tab, content) in Tab::ORDER.into_iter().zip(contents) {
                pages.active = tab;
                terminal.draw(|frame| pages.draw(frame, &ctx)).unwrap();
                let text = terminal.backend().to_string();
                assert!(
                    tabs.iter().all(|tab| text.contains(tab)) && text.contains(content),
                    "{text}"
                );
                assert!(!text.contains("%{"));
            }
        }
    }
}
