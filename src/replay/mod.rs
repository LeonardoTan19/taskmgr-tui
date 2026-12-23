//! Offline JSONL playback. No sampler, executor or live PID lookup.
mod analysis;
mod reader;
mod view;

use crate::i18n::tr;
use reader::Recording;
use std::{
    fs::File,
    io::{self, BufWriter, Write},
    ops::RangeInclusive,
    path::{Path, PathBuf},
};

#[derive(clap::Args)]
pub struct Options {
    file: PathBuf,
    #[arg(long)]
    compare: Option<PathBuf>,
    #[arg(long, default_value_t = 0)]
    from_ms: u64,
    #[arg(long)]
    to_ms: Option<u64>,
    #[arg(long, conflicts_with = "csv")]
    pub summary: bool,
    #[arg(long)]
    pub csv: Option<PathBuf>,
}

pub struct Playback {
    primary: Recording,
    other: Option<Recording>,
    range: RangeInclusive<u64>,
}

impl Recording {
    fn status(&self, name: &str) -> String {
        let dropped = self
            .dropped
            .map(|d| format!("dropped={d}"))
            .unwrap_or_else(|| tr("replay.warnings.invalid_footer").into());
        let mut status = format!("{name}  {} ms  {dropped}", self.duration);
        for (label, count) in [
            (tr("replay.warnings.corrupt_lines"), self.damaged),
            (tr("replay.warnings.clock_rollback"), self.rollbacks),
            (tr("replay.warnings.gap"), self.gaps),
        ] {
            if count > 0 {
                status.push_str(&format!("  {label}={count}"))
            }
        }
        if let Some(pid) = self.header["target"]["pid"].as_u64() {
            status.push_str(&format!("  PID {pid}"))
        }
        status
    }
}

impl Playback {
    pub fn open(options: &Options) -> io::Result<Self> {
        let primary = Recording::open(&options.file)?;
        let other = options
            .compare
            .as_deref()
            .map(Recording::open)
            .transpose()?;
        let end = options.to_ms.unwrap_or_else(|| {
            primary
                .duration
                .max(other.as_ref().map_or(0, |r| r.duration))
        });
        if options.from_ms > end {
            return Err(io::Error::other("--from-ms > --to-ms"));
        }
        Ok(Self {
            primary,
            other,
            range: options.from_ms..=end,
        })
    }
    fn summary(&mut self) -> io::Result<Vec<String>> {
        let a = analysis::analyze(&mut self.primary, "A", &self.range, None)?;
        let mut lines = vec![format!(
            "{}  samples={}",
            self.primary.status("A"),
            a.samples
        )];
        let b = if let Some(other) = &mut self.other {
            let report = analysis::analyze(other, "B", &self.range, None)?;
            lines.push(format!("{}  samples={}", other.status("B"), report.samples));
            Some(report)
        } else {
            None
        };
        lines.extend(analysis::compare(&a, b.as_ref()));
        Ok(lines
            .into_iter()
            .map(|s| s.replace(char::is_control, " "))
            .collect())
    }
    pub fn report(&mut self, path: Option<&Path>) -> io::Result<()> {
        if let Some(path) = path {
            let mut w = BufWriter::new(File::create_new(path)?);
            writeln!(w, "{}", analysis::HEADER)?;
            analysis::analyze(&mut self.primary, "A", &self.range, Some(&mut w))?;
            if let Some(other) = &mut self.other {
                analysis::analyze(other, "B", &self.range, Some(&mut w))?;
            }
            w.flush()
        } else {
            let lines = self.summary()?;
            writeln!(io::stdout().lock(), "{}", lines.join("\n"))
        }
    }
}
