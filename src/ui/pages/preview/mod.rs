//! Offline scenes. The example consumes a finished grid and never manipulates live pages.
mod fixture;

use super::{
    Pages, SettingsPage, Tab,
    page::{PageAction, PageCtx},
    processes::ProcessAction,
};
use crate::{
    config::{ProcessMode, editor::Editor},
    core::ProcessField,
    i18n,
    ui::theme,
};
use ratatui::{Terminal, backend::TestBackend, buffer::Buffer};
use std::{
    path::Path,
    time::{Duration, Instant},
};

pub use crate::{common::LOCALES, config::THEMES};

/// Main pages follow the UI registry. Settings is a separate overlay.
#[derive(Clone, Copy, Debug)]
pub struct Page(Option<Tab>);

impl Page {
    pub fn all() -> impl Iterator<Item = Self> {
        Tab::ORDER
            .into_iter()
            .map(|tab| Self(Some(tab)))
            .chain([Self(None)])
    }

    pub fn name(self) -> &'static str {
        self.0.map_or("settings", Tab::id)
    }
}

pub struct Preview<'a> {
    pub language: &'a str,
    pub theme: &'a str,
    pub heatmap: bool,
    pub readonly: bool,
    pub collapsed: bool,
    pub cpu_grid: bool,
}

impl Preview<'_> {
    pub fn render(&self, page: Page, width: u16, height: u16) -> Buffer {
        // Leave room for the 60-second history even immediately after boot.
        self.render_at(
            page,
            width,
            height,
            Instant::now() + Duration::from_secs(60),
        )
    }

    fn render_at(&self, page: Page, width: u16, height: u16, now: Instant) -> Buffer {
        i18n::select(self.language);
        theme::configure(self.theme, self.heatmap);
        let snapshot = fixture::snapshot(now);
        let mut pages = Pages {
            active: page.0.unwrap_or_default(),
            sidebar_collapsed: self.collapsed,
            ..Default::default()
        };
        match page.0 {
            None => {
                let editor = Editor::from_text(Path::new("config.toml"), None)
                    .expect("embedded default configuration");
                pages.settings = Some(SettingsPage::new(editor));
            }
            Some(Tab::Performance) => {
                pages.performance.frozen_at = Some(now);
                pages.performance.cpu_grid = self.cpu_grid;
            }
            Some(Tab::Processes) => {
                let p = &mut pages.processes;
                p.set_mode(ProcessMode::Apps);
                p.set_sort(ProcessField::Cpu, false);
                p.on_snapshot(&snapshot);
                p.handle(PageAction::Processes(ProcessAction::FoldAll));
                p.handle(PageAction::Home);
                p.handle(PageAction::Down);
            }
            _ => {}
        }
        let ctx = PageCtx {
            snapshot: &snapshot,
            readonly: self.readonly,
            sidebar_collapsed: self.collapsed,
            message: None,
            confirm: None,
            recording: None,
            termination: "",
        };
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| pages.draw(frame, &ctx)).unwrap();
        terminal.backend().buffer().clone()
    }
}

#[test]
fn every_page_uses_its_fixture_and_is_independent_of_the_clock() {
    let preview = Preview {
        language: "en-US",
        theme: "default",
        heatmap: true,
        readonly: false,
        collapsed: false,
        cpu_grid: false,
    };
    let now = Instant::now() + Duration::from_secs(60);
    let later = now + Duration::from_secs(500);
    for page in Page::all() {
        let label = match page.0 {
            Some(Tab::Processes) => "rustc.exe",
            Some(Tab::Performance) => "51.4%",
            Some(Tab::Startup) => "OneDrive",
            Some(Tab::Sessions) => "Console",
            Some(Tab::Services) => "AudioSrv",
            Some(Tab::Network) => "192.0.2.10",
            Some(Tab::System) => "Windows 11",
            None => "config.toml",
        };
        let buf = preview.render_at(page, 112, 26, now);
        let text = buf
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(text.contains(label), "{page:?}");
        assert_eq!(buf, preview.render_at(page, 112, 26, later));
    }
}
