mod confirmation;
mod dispatch;
mod keymap;
mod messages;
mod recording;
mod run;
mod settings;
mod tabs;

pub use run::run;

#[cfg(test)]
pub(crate) use settings::save as save_setting;
