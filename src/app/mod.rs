mod confirmation;
mod dispatch;
mod keymap;
mod messages;
mod run;
mod settings;

pub use run::run;

#[cfg(test)]
pub(crate) use settings::save as save_setting;
