use crate::common::LANGUAGE_CHOICES;
use clap::{CommandFactory, FromArgMatches, Parser, builder::PossibleValuesParser};

const LOG_LEVELS: &[&str] = &["off", "error", "warn", "info", "debug", "trace"];

#[derive(Parser)]
#[command(version)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
    #[arg(
        global = true,
        long,
        value_parser = PossibleValuesParser::new(LANGUAGE_CHOICES.iter().copied())
    )]
    pub lang: Option<String>,
    #[arg(
        global = true,
        long,
        value_parser = PossibleValuesParser::new(LOG_LEVELS.iter().copied())
    )]
    pub log_level: Option<String>,
    #[arg(global = true, long)]
    pub readonly: bool,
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

#[cfg(test)]
struct HelpEntry {
    command: Option<&'static str>,
    arg: Option<&'static str>,
    key: &'static str,
}

// Single declaration of every CLI help string and the key that localizes it.
macro_rules! cli_help {
    (
        about $about:literal,
        args { $($arg:literal => $key:literal),* $(,)? }
        $(
            subcommand $command:literal {
                about $sub_about:literal,
                args { $($sub_arg:literal => $sub_key:literal),* $(,)? }
            }
        )*
    ) => {
        #[cfg(test)]
        const CLI_HELP: &[HelpEntry] = &[
            HelpEntry { command: None, arg: None, key: $about },
            $(HelpEntry { command: None, arg: Some($arg), key: $key },)*
            $(
                HelpEntry { command: Some($command), arg: None, key: $sub_about },
                $(HelpEntry { command: Some($command), arg: Some($sub_arg), key: $sub_key },)*
            )*
        ];

        fn localize_command(command: clap::Command) -> clap::Command {
            let command = command.about(crate::i18n::tr($about));
            let command = command $(.mut_arg($arg, |arg| arg.help(crate::i18n::tr($key))))*;
            $(
                let command = command.mut_subcommand($command, |sub| {
                    let sub = sub.about(crate::i18n::tr($sub_about));
                    let sub = sub $(.mut_arg($sub_arg, |arg| arg.help(crate::i18n::tr($sub_key))))*;
                    sub
                });
            )*
            command
        }
    };
}

cli_help! {
    about "cli.about",
    args {
        "lang" => "cli.lang",
        "log_level" => "cli.log_level",
        "readonly" => "cli.readonly",
        "config" => "cli.config",
    }
    subcommand "record" {
        about "cli.record.about",
        args {
            "interval" => "cli.record.interval",
            "output" => "cli.record.output",
            "duration" => "cli.record.duration",
            "process" => "cli.record.process",
            "process_name" => "cli.record.process_name",
        }
    }
    subcommand "replay" {
        about "cli.replay.about",
        args {
            "file" => "cli.replay.file",
            "compare" => "cli.replay.compare",
            "from_ms" => "cli.replay.from_ms",
            "to_ms" => "cli.replay.to_ms",
            "summary" => "cli.replay.summary",
            "csv" => "cli.replay.csv",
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
        localize_command(Self::command())
    }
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
    Record(crate::record::headless::Options),
    Replay(crate::replay::Options),
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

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
    fn help_follows_locale_and_uses_registered_help() {
        for (locale, _) in crate::common::LOCALES {
            crate::i18n::select(locale);
            for entry in CLI_HELP {
                let mut args = vec!["taskmgr-tui"];
                if let Some(command) = entry.command {
                    args.push(command);
                }
                args.push("--help");
                let help = Cli::localized_command()
                    .try_get_matches_from(args)
                    .unwrap_err()
                    .to_string();
                let expected = crate::i18n::tr(entry.key);
                assert_ne!(expected, entry.key, "{locale} missing {}", entry.key);
                assert!(
                    help.contains(expected),
                    "{locale} {:?} {:?}: {} missing in {help}",
                    entry.command,
                    entry.arg,
                    entry.key
                );
                assert!(!help.contains("%{"), "{locale}: {help}");
                if *locale == "en-US" {
                    assert!(
                        !help.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)),
                        "{help}"
                    );
                }
            }
            let help = Cli::localized_command()
                .try_get_matches_from(["taskmgr-tui", "--help"])
                .unwrap_err()
                .to_string();
            for (tag, _) in crate::common::LOCALES {
                assert!(help.contains(tag), "{tag} missing in {help}");
            }
        }
        crate::i18n::select(crate::common::DEFAULT_LOCALE);
    }

    #[test]
    fn help_registry_covers_every_argument_and_subcommand() {
        fn collect(
            path: Option<String>,
            command: &clap::Command,
            globals: &BTreeSet<String>,
            out: &mut BTreeMap<Option<String>, BTreeSet<String>>,
        ) {
            let args = command
                .get_arguments()
                .map(|arg| arg.get_id().as_str().to_owned())
                .filter(|id| !matches!(id.as_str(), "help" | "version"))
                .filter(|id| path.is_none() || !globals.contains(id))
                .collect();
            out.insert(path.clone(), args);
            for sub in command.get_subcommands() {
                if sub.get_name() == "help" {
                    continue;
                }
                collect(Some(sub.get_name().to_owned()), sub, globals, out);
            }
        }

        let mut command = Cli::command();
        command.build();
        let globals: BTreeSet<_> = command
            .get_arguments()
            .filter(|arg| arg.is_global_set())
            .map(|arg| arg.get_id().as_str().to_owned())
            .collect();
        let mut actual = BTreeMap::new();
        collect(None, &command, &globals, &mut actual);

        let mut registered: BTreeMap<Option<String>, BTreeSet<String>> = BTreeMap::new();
        for entry in CLI_HELP {
            let command = entry.command.map(str::to_owned);
            registered.entry(command).or_default();
            if let Some(arg) = entry.arg {
                registered
                    .entry(entry.command.map(str::to_owned))
                    .or_default()
                    .insert(arg.to_owned());
            }
        }
        assert_eq!(actual, registered);
    }
}
