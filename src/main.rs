mod app;
mod cli;
mod collect;
mod commands;
mod common;
mod core;
mod events;
mod sources;
mod terminal;
mod ui;

use clap::Parser;
use color_eyre::eyre::{Result, eyre};

fn main() -> Result<()> {
    color_eyre::install()?;
    let cli = cli::Cli::parse();
    // Worker panics are isolated locally. Printing a panic report while the
    // alternate screen is active would corrupt it, even for a caught panic.
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let result = std::panic::catch_unwind(|| {
        let mut session = terminal::init()?;
        app::run(
            &mut session,
            cli.readonly,
            sources::termination_description(),
        )
    });
    std::panic::set_hook(previous);
    match result {
        Ok(status) => Ok(status?),
        Err(payload) => {
            let message = payload
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| payload.downcast_ref::<&str>().copied())
                .unwrap_or("未知错误");
            Err(eyre!("界面异常退出：{message}"))
        }
    }
}
