//! Render the live UI from fixed snapshots, without a terminal or sampling workers.
mod svg;

use clap::{Parser, ValueEnum, builder::PossibleValuesParser};
use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
    process::{Command, Stdio},
};
use taskmgr_tui::preview::{LOCALES, Page, Preview, THEMES};

#[derive(Clone, Copy, Debug, ValueEnum, PartialEq, Eq)]
enum Format {
    Svg,
    Png,
    Both,
}

#[derive(Clone, Copy, Debug)]
struct Size(u16, u16);

impl std::str::FromStr for Size {
    type Err = &'static str;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let err = "expected COLSxROWS (26..=400 columns, 6..=160 rows)";
        let (w, h) = s.split_once(['x', 'X', '×']).ok_or(err)?;
        match (w.parse(), h.parse()) {
            (Ok(w @ 26..=400), Ok(h @ 6..=160)) => Ok(Self(w, h)),
            _ => Err(err),
        }
    }
}

#[derive(Parser, Debug)]
#[command(
    about = "Render taskmgr-tui pages with synthetic data. Comma-separated options form a matrix."
)]
struct Options {
    /// Pages to render (default: all).
    #[arg(long, value_delimiter = ',',
          value_parser = PossibleValuesParser::new(Page::all().map(Page::name)))]
    page: Vec<String>,
    #[arg(long, value_delimiter = ',', default_value = "zh-CN",
          value_parser = PossibleValuesParser::new(LOCALES.iter().map(|&(tag, _)| tag)))]
    lang: Vec<String>,
    #[arg(long, value_delimiter = ',', default_value = "default",
          value_parser = PossibleValuesParser::new(THEMES.iter().copied()))]
    theme: Vec<String>,
    /// Terminal dimensions in columns x rows.
    #[arg(long, value_delimiter = ',', default_value = "112x26")]
    size: Vec<Size>,
    /// PNG output requires rsvg-convert on PATH.
    #[arg(long, value_enum, default_value = "svg")]
    format: Format,
    #[arg(long, default_value = "target/preview")]
    out: PathBuf,
    /// Compare against existing output without writing any files.
    #[arg(long)]
    check: bool,
    /// Collapse the sidebar in desktop layouts.
    #[arg(long)]
    collapsed: bool,
    /// Show read-only controls and badge.
    #[arg(long)]
    readonly: bool,
    /// Show logical CPU charts on the performance page.
    #[arg(long)]
    cpu_grid: bool,
    /// Disable resource shading on the process page.
    #[arg(long)]
    no_heatmap: bool,
}

fn png(svg: &str) -> io::Result<Vec<u8>> {
    let mut converter = Command::new("rsvg-convert")
        .arg("--format=png")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("cannot start rsvg-convert ({e}). Install librsvg or use --format svg"),
            )
        })?;
    let sent = converter.stdin.take().unwrap().write_all(svg.as_bytes());
    let result = converter.wait_with_output()?;
    sent?;
    if !result.status.success() || !result.stdout.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(io::Error::other(format!(
            "rsvg-convert failed ({})",
            result.status
        )));
    }
    Ok(result.stdout)
}

fn main() -> io::Result<()> {
    let options = Options::parse();
    crossterm::style::force_color_output(true);
    run(&options)
}

fn run(options: &Options) -> io::Result<()> {
    if !options.check {
        fs::create_dir_all(&options.out)?;
    }
    let mut differences = 0;
    let pages: Vec<_> = Page::all()
        .filter(|page| {
            options.page.is_empty() || options.page.iter().any(|name| name == page.name())
        })
        .collect();
    let mut suffix = String::new();
    for (active, label) in [
        (options.cpu_grid, ".cpu-grid"),
        (options.collapsed, ".collapsed"),
        (options.readonly, ".readonly"),
        (options.no_heatmap, ".no-heatmap"),
    ] {
        if active {
            suffix.push_str(label);
        }
    }
    for lang in &options.lang {
        for theme in &options.theme {
            let preview = Preview {
                language: lang,
                theme,
                heatmap: !options.no_heatmap,
                readonly: options.readonly,
                collapsed: options.collapsed,
                cpu_grid: options.cpu_grid,
            };
            for &size in &options.size {
                for &page in &pages {
                    let stem = format!(
                        "{}.{lang}.{theme}.{}x{}{suffix}",
                        page.name(),
                        size.0,
                        size.1
                    );
                    let buffer = preview.render(page, size.0, size.1);
                    let svg = svg::encode(&buffer, &stem);
                    if options.format != Format::Png {
                        differences += options.output(&stem, "svg", svg.as_bytes())?;
                    }
                    if options.format != Format::Svg {
                        differences += options.output(&stem, "png", &png(&svg)?)?;
                    }
                }
            }
        }
    }
    if differences != 0 {
        return Err(io::Error::other(format!(
            "{differences} previews differ or could not be read"
        )));
    }
    Ok(())
}

impl Options {
    /// Count missing and changed files so a check reports every difference in one run.
    fn output(&self, stem: &str, ext: &str, bytes: &[u8]) -> io::Result<usize> {
        let path = self.out.join(format!("{stem}.{ext}"));
        if self.check {
            match fs::read(&path) {
                Ok(expected) if expected == bytes => return Ok(0),
                Ok(_) => eprintln!("changed: {}", path.display()),
                Err(e) => eprintln!("{}: {e}", path.display()),
            }
            return Ok(1);
        }
        fs::write(&path, bytes)
            .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?;
        println!("{}", path.display());
        Ok(0)
    }
}

#[cfg(test)]
mod tests;
