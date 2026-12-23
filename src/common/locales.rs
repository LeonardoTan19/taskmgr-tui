// `(tag, native name)`; choices and config/CLI options derive from this list.
macro_rules! locales {
    ($($tag:literal => $name:literal),+ $(,)?) => {
        pub const LOCALES: &[(&str, &str)] = &[$(($tag, $name)),+];
        pub const LANGUAGE_CHOICES: &[&str] = &["auto", $($tag),+];
    };
}
locales! {
    "en-US" => "English",
    "zh-CN" => "中文",
}
pub const DEFAULT_LOCALE: &str = "en-US";
