use std::borrow::Cow;

use ratatui::{
    Frame,
    layout::{
        Constraint::{Fill, Length},
        Layout, Rect,
    },
    style::{Color, Style, Stylize},
    text::Line,
    widgets::{Block, Clear, Paragraph, Row, Table, TableState},
};

use super::ProcessPage;
use crate::{
    collect::{SampleState, Snapshot},
    core::ProcessRow,
    ui::PageCtx,
};

const PANEL: Color = Color::Indexed(235);
const ACCENT: Color = Color::LightCyan;
const MUTED: Color = Color::Indexed(250);

impl ProcessPage {
    pub fn draw(&mut self, frame: &mut Frame<'_>, ctx: &PageCtx<'_>) {
        self.confirm_visible = false;
        let area = frame.area();
        if area.width < 22 || area.height < 5 {
            frame.render_widget("请放大终端", area);
            return;
        }
        let [title, table, status, keys] =
            Layout::vertical([Length(1), Fill(1), Length(1), Length(1)]).areas(area);
        let rows = ctx
            .snapshot
            .processes
            .data
            .as_deref()
            .map_or(&[][..], Vec::as_slice);
        let (start, selected) = self.viewport(rows.len(), usize::from(table.height - 1));
        let position = selected.map_or(0, |index| start + index + 1);
        let mode = if ctx.readonly { " 只读 " } else { " 可写 " };
        let heading = if area.width >= 48 {
            format!(" taskmgr-tui   进程   Tab 性能   {position}/{}", rows.len())
        } else {
            format!(" Tab 性能 {position}/{}", rows.len())
        };
        let [left, right] = Layout::horizontal([Fill(1), Length(6)]).areas(title);
        frame.render_widget(Paragraph::new(heading).bg(PANEL).fg(ACCENT).bold(), left);
        let badge = if ctx.readonly { Color::Yellow } else { ACCENT };
        frame.render_widget(Paragraph::new(mode).bg(badge).black().bold(), right);

        let visible = rows.iter().skip(start).take(usize::from(table.height - 1));
        draw_table(frame, table, visible, selected);
        if rows.is_empty() {
            let text = match ctx.snapshot.processes.state {
                SampleState::Pending => "正在采集进程…",
                SampleState::Ready => "没有进程",
                _ => "暂无进程数据",
            };
            let center = Rect::new(table.x, table.y + table.height / 2, table.width, 1);
            frame.render_widget(Line::from(text).centered().fg(MUTED), center);
        }

        let (status_text, color) = match ctx.message {
            Some(message) => (message.to_owned(), Color::Yellow),
            None if ctx.snapshot.processes.state == SampleState::Ready && !rows.is_empty() => {
                match self.selected(ctx.snapshot) {
                    None => (" ↑↓ 重新选择进程".into(), MUTED),
                    Some(row) if !ctx.readonly && row.target.is_none() => {
                        (" 此进程仅供查看".into(), MUTED)
                    }
                    Some(_) => health(ctx.snapshot),
                }
            }
            None => health(ctx.snapshot),
        };
        frame.render_widget(Paragraph::new(status_text).bg(PANEL).fg(color), status);
        if let Some(target) = ctx.confirm {
            confirm(frame, target, ctx.termination);
            self.confirm_visible = true;
            return;
        }
        let hints = match (keys.width, ctx.readonly) {
            (64.., true) => " ↑↓/jk 移动   PgUp/PgDn 翻页   Home/End 首尾   F5/r 刷新   q 退出",
            (76.., false) => {
                " ↑↓/jk 移动   PgUp/PgDn 翻页   Home/End 首尾   F5/r 刷新   Del/x 结束   q 退出"
            }
            (38.., true) => " ↑↓ 移动   r 刷新   q 退出",
            (38.., false) => " ↑↓ 移动   r 刷新   x 结束   q 退出",
            (_, true) => "r 刷新  q 退出",
            (_, false) => "x 结束  r 刷新  q 退出",
        };
        frame.render_widget(Line::from(hints).fg(ACCENT), keys);
    }
}

fn health(snapshot: &Snapshot) -> (String, Color) {
    let error = match snapshot.processes.state {
        SampleState::Pending => return (" 等待首次采样".into(), MUTED),
        SampleState::Ready => {
            return (
                format!(" 采样间隔  {:?}", snapshot.processes.interval),
                MUTED,
            );
        }
        SampleState::Failed(error) => error.to_string(),
        SampleState::Stopped => "采样已停止".into(),
    };
    let age = snapshot
        .processes
        .sampled_instant
        .map(|t| format!(" · 上次更新于 {} 秒前", t.elapsed().as_secs()));
    (
        format!(" {error}{}", age.unwrap_or_default()),
        Color::LightRed,
    )
}

fn draw_table<'a>(
    frame: &mut Frame<'_>,
    area: Rect,
    rows: impl Iterator<Item = &'a ProcessRow>,
    selected: Option<usize>,
) {
    let mut widths = vec![Fill(1), Length(10)];
    let mut labels = vec![Line::from("进程名称"), Line::from("PID").right_aligned()];
    if area.width >= 32 {
        widths.push(Length(7));
        labels.push(Line::from("CPU").right_aligned());
    }
    if area.width >= 46 {
        widths.push(Length(11));
        labels.push(Line::from("内存").right_aligned());
    }
    let body = rows.map(|row| {
        let mut cells = vec![
            Line::from(clean_name(&row.name)),
            Line::from(row.key.pid.to_string()).right_aligned(),
        ];
        if area.width >= 32 {
            let cpu = row
                .cpu_percent
                .map_or_else(|| "—".into(), |cpu| format!("{cpu:.1}%"));
            cells.push(Line::from(cpu).right_aligned());
        }
        if area.width >= 46 {
            cells.push(Line::from(memory(row.memory_bytes)).right_aligned());
        }
        Row::new(cells)
    });
    let table = Table::new(body, widths)
        .header(Row::new(labels).fg(MUTED).bg(Color::Indexed(238)).bold())
        .highlight_symbol("› ")
        .row_highlight_style(Style::new().fg(ACCENT).bg(Color::Indexed(24)).bold());
    frame.render_stateful_widget(
        table,
        area,
        &mut TableState::default().with_selected(selected),
    );
}

// Process names may contain line breaks, terminal controls or bidi overrides.
// Keep them confined to one visible field, especially in the confirmation dialog.
fn clean_name(name: &str) -> Cow<'_, str> {
    let unsafe_char = |ch: char| {
        ch.is_control() || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    if name.contains(unsafe_char) {
        Cow::Owned(name.replace(unsafe_char, "�"))
    } else {
        Cow::Borrowed(name)
    }
}

fn memory(bytes: u64) -> String {
    let mut value = bytes as f64;
    for unit in ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"] {
        if value < 1024. {
            return format!("{value:.1} {unit}");
        }
        value /= 1024.;
    }
    unreachable!("all u64 byte counts fit into EiB")
}

fn confirm(frame: &mut Frame<'_>, target: &ProcessRow, termination: &str) {
    let area = frame.area().centered(Length(54), Length(7));
    let panel = if area.height >= 7 && area.width >= 26 {
        Block::bordered().border_style(Color::Yellow)
    } else {
        Block::default()
    }
    .bg(PANEL)
    .white();
    let inner = panel.inner(area);
    frame.render_widget(Clear, area);
    frame.render_widget(panel, area);
    let lines = vec![
        Line::from(format!("确认{termination}进程？"))
            .yellow()
            .bold(),
        Line::from(clean_name(&target.name)).bold(),
        Line::from(format!("PID {}", target.key.pid)),
        Line::from("未保存的工作可能丢失").fg(MUTED),
        Line::from("y 确认   n/Esc 取消").fg(ACCENT).bold(),
    ];
    frame.render_widget(Paragraph::new(lines).centered(), inner);
}
