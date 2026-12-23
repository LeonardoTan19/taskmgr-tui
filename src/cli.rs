use crate::i18n::tr;
use clap::{CommandFactory, FromArgMatches, Parser};

const LOG_LEVELS: &[&str] = &["off", "error", "warn", "info", "debug", "trace"];

fn parse_choice(input: &str, values: &'static [&'static str]) -> Result<String, String> {
    if values.contains(&input) {
        return Ok(input.to_owned());
    }
    Err(msg!("cli.invalid_value", values = values.join(", ")))
}

fn parse_language(input: &str) -> Result<String, String> {
    parse_choice(input, crate::i18n::LANGUAGE_CHOICES)
}

fn parse_level(input: &str) -> Result<String, String> {
    parse_choice(input, LOG_LEVELS)
}

#[derive(Parser)]
#[command(version)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
    /// 界面语言
    #[arg(global = true, long, value_parser = parse_language)]
    pub lang: Option<String>,
    /// 日志级别
    #[arg(global = true, long, value_parser = parse_level)]
    pub log_level: Option<String>,
    /// 只允许查看，禁止结束进程、启停服务和切换启动项
    #[arg(global = true, long)]
    pub readonly: bool,
    /// 从指定的 TOML 文件加载采样周期、历史点数与只读设置
    #[arg(global = true, long, value_name = "PATH")]
    pub config: Option<std::path::PathBuf>,
}

impl crate::config::Settings {
    pub fn apply_cli(&mut self, cli: &crate::cli::Cli) {
        self.readonly |= cli.readonly;
        if let Some(lang) = &cli.lang {
            self.language.clone_from(lang)
        }
        if let Some(level) = &cli.log_level {
            self.level.clone_from(level)
        } else if let Ok(filter) = std::env::var("RUST_LOG")
            && !filter.is_empty()
            && tracing_subscriber::EnvFilter::try_new(&filter).is_ok()
        {
            self.level = filter
        }
    }
}

impl Cli {
    pub fn parse() -> Self {
        crate::i18n::select(&requested_language(std::env::args_os().skip(1)));
        let matches = Self::localized_command().get_matches();
        <Self as FromArgMatches>::from_arg_matches(&matches).unwrap_or_else(|error| error.exit())
    }

    fn localized_command() -> clap::Command {
        Self::command()
            .about(tr("cli.about"))
            .mut_arg("lang", |arg| {
                arg.help(help_with_choices("cli.lang", crate::i18n::LANGUAGE_CHOICES))
            })
            .mut_arg("log_level", |arg| {
                arg.help(help_with_choices("cli.log_level", LOG_LEVELS))
            })
            .mut_arg("readonly", |arg| arg.help(tr("cli.readonly")))
            .mut_arg("config", |arg| arg.help(tr("cli.config")))
            .mut_subcommand("record", |command| {
                command
                    .about(tr("cli.record"))
                    .mut_arg("interval", |arg| arg.help(tr("cli.record.interval")))
                    .mut_arg("output", |arg| arg.help(tr("cli.record.output")))
                    .mut_arg("duration", |arg| arg.help(tr("cli.record.duration")))
                    .mut_arg("process", |arg| arg.help(tr("cli.record.process")))
                    .mut_arg("process_name", |arg| {
                        arg.help(tr("cli.record.process_name"))
                    })
            })
            .mut_subcommand("replay", |command| {
                command
                    .about(tr("cli.replay"))
                    .mut_arg("file", |arg| arg.help(tr("cli.replay.file")))
                    .mut_arg("compare", |arg| arg.help(tr("cli.replay.compare")))
                    .mut_arg("from_ms", |arg| arg.help(tr("cli.replay.from_ms")))
                    .mut_arg("to_ms", |arg| arg.help(tr("cli.replay.to_ms")))
                    .mut_arg("summary", |arg| arg.help(tr("cli.replay.summary")))
                    .mut_arg("csv", |arg| arg.help(tr("cli.replay.csv")))
            })
    }
}

fn help_with_choices(key: &'static str, values: &[&str]) -> String {
    format!(
        "{} {}",
        tr(key),
        msg!("cli.possible_values", values = values.join(", "))
    )
}

struct EarlyOptions {
    lang: Option<String>,
    config: Option<std::path::PathBuf>,
}

fn early_options(args: impl Iterator<Item = std::ffi::OsString>) -> EarlyOptions {
    let mut args = args;
    let mut options = EarlyOptions {
        lang: None,
        config: None,
    };
    while let Some(arg) = args.next() {
        let arg = arg.to_string_lossy();
        if arg == "--" {
            break;
        } else if let Some(value) = arg.strip_prefix("--lang=") {
            options.lang = Some(value.to_owned());
        } else if arg == "--lang" {
            options.lang = args
                .next()
                .map(|value| value.to_string_lossy().into_owned());
        } else if let Some(value) = arg.strip_prefix("--config=") {
            options.config = Some(value.into());
        } else if arg == "--config" {
            options.config = args.next().map(std::path::PathBuf::from);
        }
    }
    options
}

/// Resolve the language before clap parses so `--help` follows the same
/// precedence as the running app: `--lang`, then the selected config file,
/// then `auto` environment detection.
fn requested_language(args: impl Iterator<Item = std::ffi::OsString>) -> String {
    let options = early_options(args);
    if let Some(lang) = options.lang {
        return lang;
    }
    let explicit = options.config.is_some();
    let path = options.config.or_else(crate::sources::config_path);
    crate::config::Settings::load(path.as_deref(), explicit).language
}

#[derive(clap::Subcommand)]
pub enum Command {
    /// 前台录制系统性能，可附加一个进程。按 Ctrl+C 停止
    Record(crate::record::headless::Options),
    /// 只读回放 JSONL v2，支持区间统计与导出
    Replay(crate::replay::Options),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn early_language_prefers_cli_over_config_and_falls_back_to_auto() {
        let path =
            std::env::temp_dir().join(format!("taskmgr-cli-lang-{}.toml", std::process::id()));
        std::fs::write(&path, "[ui]\nlanguage = 'zh-CN'\n").unwrap();
        fn args(items: &[String]) -> impl Iterator<Item = std::ffi::OsString> + '_ {
            items.iter().cloned().map(Into::into)
        }
        let config = path.to_string_lossy().into_owned();
        assert_eq!(
            requested_language(args(&["--config".into(), config.clone()])),
            "zh-CN"
        );
        assert_eq!(
            requested_language(args(&[format!("--config={config}")])),
            "zh-CN"
        );
        assert_eq!(
            requested_language(args(&[
                format!("--config={config}"),
                "--lang".into(),
                "en-US".into(),
            ])),
            "en-US"
        );
        assert_eq!(
            requested_language(args(
                &["--lang=zh-CN".into(), format!("--config={config}"),]
            )),
            "zh-CN"
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn help_follows_locale_and_lists_registered_languages() {
        for (locale, _) in crate::i18n::LOCALES {
            crate::i18n::select(locale);
            let help = Cli::localized_command()
                .try_get_matches_from(["taskmgr-tui", "--help"])
                .unwrap_err()
                .to_string();
            assert!(help.contains(tr("cli.about")), "{help}");
            assert!(help.contains(tr("cli.lang")), "{help}");
            let values = crate::i18n::LANGUAGE_CHOICES.join(", ");
            assert!(
                help.contains(&msg!("cli.possible_values", values = values)),
                "{help}"
            );
            for (tag, _) in crate::i18n::LOCALES {
                assert!(help.contains(tag), "{tag} missing in {help}");
            }
            if *locale == "zh-CN" {
                assert!(!help.contains("possible values"), "{help}");
            }
            for key in ["cli.record.interval", "cli.record.process_name"] {
                let help = Cli::localized_command()
                    .try_get_matches_from(["taskmgr-tui", "record", "--help"])
                    .unwrap_err()
                    .to_string();
                assert!(help.contains(tr(key)), "{key} missing in {help}");
            }
            for key in ["cli.replay.file", "cli.replay.csv"] {
                let help = Cli::localized_command()
                    .try_get_matches_from(["taskmgr-tui", "replay", "--help"])
                    .unwrap_err()
                    .to_string();
                assert!(help.contains(tr(key)), "{key} missing in {help}");
            }
        }
        crate::i18n::select(crate::i18n::DEFAULT_LOCALE);
    }
}
