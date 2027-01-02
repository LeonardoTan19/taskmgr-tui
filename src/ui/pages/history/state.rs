use std::time::{SystemTime, UNIX_EPOCH};

use ratatui::{layout::Rect, widgets::TableState};

use crate::{
    history::{
        HistoryStatus, MetricKind, ProcessSnapshotRow, QueryRequest, QueryResponse, ZOOM_PRESETS_MS,
    },
    ui::{Page, PageAction, PageCtx, PageIntent},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryAction {
    CursorLeft,
    CursorRight,
    PageLeft,
    PageRight,
    ZoomIn,
    ZoomOut,
    RangeStart,
    RangeEnd,
    ClearRange,
    FollowLatest,
    NextMetric,
    PrevMetric,
    SelectMetric(MetricKind),
}

pub struct HistoryPage {
    pub metric: MetricKind,
    /// Index into `ZOOM_PRESETS_MS` (default 1 = 15 minutes).
    pub zoom_index: usize,
    pub follow: bool,
    pub cursor_ms: Option<i64>,
    pub window_end_ms: i64,
    pub range_start_ms: Option<i64>,
    pub range_end_ms: Option<i64>,
    pub plot_buckets: usize,
    pub status: HistoryStatus,
    pub response: Option<QueryResponse>,
    pub table_state: TableState,
    pub(super) shortcuts: crate::ui::widgets::shortcuts::Shortcuts,
    pub(super) metric_areas: [(MetricKind, Rect); 5],
    pub(super) chart_area: Rect,
    pub(super) table_area: Rect,
    pub(super) dirty: bool,
    pub(super) last_query_ms: i64,
    /// Last request sequence assigned by `HistoryService::request_query`.
    pub(super) pending_seq: u64,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

impl Default for HistoryPage {
    fn default() -> Self {
        Self {
            metric: MetricKind::Cpu,
            zoom_index: 1, // 15m default
            follow: true,
            cursor_ms: None,
            window_end_ms: now_ms(),
            range_start_ms: None,
            range_end_ms: None,
            plot_buckets: 60,
            status: HistoryStatus::default(),
            response: None,
            table_state: TableState::default(),
            shortcuts: Default::default(),
            metric_areas: [(MetricKind::Cpu, Rect::default()); 5],
            chart_area: Rect::default(),
            table_area: Rect::default(),
            dirty: true,
            last_query_ms: 0,
            pending_seq: 0,
        }
    }
}

impl HistoryPage {
    pub fn zoom_ms(&self) -> i64 {
        ZOOM_PRESETS_MS[self.zoom_index.min(ZOOM_PRESETS_MS.len() - 1)]
    }

    pub fn window_bounds(&self) -> (i64, i64) {
        let span = self.zoom_ms();
        let end = self.window_end_ms;
        (end.saturating_sub(span), end)
    }

    pub fn active_range(&self) -> Option<(i64, i64)> {
        match (self.range_start_ms, self.range_end_ms) {
            (Some(a), Some(b)) => Some((a.min(b), a.max(b))),
            _ => None,
        }
    }

    pub fn has_range(&self) -> bool {
        self.range_start_ms.is_some() || self.range_end_ms.is_some()
    }

    pub fn mark_entered(&mut self) {
        self.follow = true;
        self.cursor_ms = None;
        self.window_end_ms = self.known_latest_ms().unwrap_or_else(now_ms);
        self.dirty = true;
    }

    pub fn force_refresh(&mut self) {
        if self.follow {
            self.window_end_ms = self.known_latest_ms().unwrap_or_else(now_ms);
        }
        self.dirty = true;
    }

    pub fn set_status(&mut self, status: HistoryStatus) {
        self.status = status;
    }

    /// Records the sequence assigned by `HistoryService::request_query`.
    pub fn mark_query_sent(&mut self, seq: u64) {
        self.pending_seq = seq;
    }

    pub fn known_latest_ms(&self) -> Option<i64> {
        let from_resp = self.response.as_ref().and_then(|r| r.latest_ms);
        match (self.status.range_end_ms, from_resp) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    pub fn known_earliest_ms(&self) -> Option<i64> {
        let from_resp = self
            .response
            .as_ref()
            .and_then(|r| r.db_range)
            .map(|(s, _)| s);
        match (self.status.range_start_ms, from_resp) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    pub fn apply_response(&mut self, resp: QueryResponse) -> bool {
        if resp.seq < self.pending_seq {
            return false;
        }
        self.response = Some(resp);
        let len = self.sorted_processes().len();
        if len == 0 {
            self.table_state.select(None);
        } else if let Some(sel) = self.table_state.selected()
            && sel >= len
        {
            self.table_state.select(Some(len - 1));
        }
        true
    }

    pub fn take_query_request(&mut self, now_wall_ms: i64, force: bool) -> Option<QueryRequest> {
        // Refresh at 1s for 5m/15m live views and 5s for >=1h windows.
        let refresh_ms = if self.zoom_ms() <= 900_000 {
            1_000
        } else {
            5_000
        };
        let refresh_due =
            self.follow && now_wall_ms.saturating_sub(self.last_query_ms) >= refresh_ms;
        if !self.dirty && !force && !refresh_due {
            return None;
        }
        self.dirty = false;
        self.last_query_ms = now_wall_ms;
        if self.follow {
            self.window_end_ms = self
                .known_latest_ms()
                .map_or(now_wall_ms, |e| e.max(now_wall_ms));
            self.cursor_ms = None;
        }
        let (start_ms, end_ms) = self.window_bounds();
        Some(QueryRequest {
            seq: 0, // Assigned authoritatively by HistoryService::request_query
            metric: self.metric,
            start_ms,
            end_ms,
            buckets: self.plot_buckets.max(10),
            cursor_ms: if self.follow { None } else { self.cursor_ms },
            range: self.active_range(),
        })
    }

    pub fn sorted_processes(&self) -> Vec<&ProcessSnapshotRow> {
        let Some(resp) = self.response.as_ref() else {
            return Vec::new();
        };
        let slice = if let Some(interval) = &resp.interval {
            interval.processes.as_slice()
        } else if let Some(snap) = &resp.snapshot {
            snap.processes.as_slice()
        } else {
            return Vec::new();
        };
        let mut rows: Vec<&ProcessSnapshotRow> = slice.iter().collect();
        let metric = self.metric;
        let is_interval = resp.interval.is_some();
        rows.sort_by(|a, b| {
            let key = |p: &ProcessSnapshotRow| -> f64 {
                match metric {
                    MetricKind::Cpu => p.cpu_peak.or(p.cpu_avg).unwrap_or(-1.0),
                    MetricKind::Memory => p.memory_peak.unwrap_or(-1.0),
                    MetricKind::Disk => {
                        if is_interval {
                            p.disk_bytes_est as f64
                        } else {
                            p.disk_bps.unwrap_or(-1.0)
                        }
                    }
                    MetricKind::Network => {
                        if is_interval {
                            p.network_bytes_est as f64
                        } else {
                            p.network_bps.unwrap_or(-1.0)
                        }
                    }
                    MetricKind::Gpu => p.gpu_avg.unwrap_or(-1.0),
                }
            };
            key(b)
                .total_cmp(&key(a))
                .then_with(|| a.pid.cmp(&b.pid))
                .then_with(|| a.instance_key.cmp(&b.instance_key))
        });
        rows
    }

    fn bucket_bounds_for(&self, cursor: i64) -> Option<(i64, i64)> {
        if let Some(resp) = &self.response
            && let Some(b) = resp
                .chart
                .iter()
                .find(|b| cursor >= b.start_ms && cursor <= b.end_ms)
        {
            return Some((b.start_ms, b.end_ms));
        }
        let (start, end) = self.window_bounds();
        if end <= start || cursor < start || cursor > end {
            return None;
        }
        let count = self.plot_buckets.max(10) as f64;
        let bw = (end - start) as f64 / count;
        let idx =
            (((cursor - start) as f64 / bw).floor() as usize).min(self.plot_buckets.max(10) - 1);
        let bs = start + (idx as f64 * bw).floor() as i64;
        let be = if idx + 1 == self.plot_buckets.max(10) {
            end
        } else {
            start + ((idx + 1) as f64 * bw).floor() as i64
        };
        Some((bs, be.max(bs + 1)))
    }

    pub fn step_cursor(&mut self, dir: i64) {
        let (start, end) = self.window_bounds();
        let step = ((end - start) / self.plot_buckets.max(10) as i64).max(1_000);
        let mut next = if self.follow || self.cursor_ms.is_none() {
            // Entering cursor mode from Follow: anchor on the rightmost populated
            // bucket (or latest known timestamp), stepping further only on jumps.
            let anchor = self
                .response
                .as_ref()
                .and_then(|r| r.chart.iter().rev().find(|b| b.count > 0))
                .map(|b| b.start_ms + (b.end_ms - b.start_ms) / 2)
                .or_else(|| self.known_latest_ms())
                .unwrap_or(end.saturating_sub(step / 2));
            if dir.abs() > 1 {
                anchor.saturating_add(dir.saturating_mul(step))
            } else {
                anchor
            }
        } else {
            self.cursor_ms
                .unwrap_or(end)
                .saturating_add(dir.saturating_mul(step))
        };
        if let (Some(rs), Some(re)) = (self.known_earliest_ms(), self.known_latest_ms()) {
            next = next.clamp(rs, re);
        }
        self.follow = false;
        self.cursor_ms = Some(next);
        let span = self.zoom_ms();
        if next < start {
            self.window_end_ms = next.saturating_add(span);
        } else if next > end {
            self.window_end_ms = next;
        }
        self.dirty = true;
    }

    pub fn zoom(&mut self, zoom_in: bool) {
        let prev = self.zoom_index;
        if zoom_in {
            self.zoom_index = self.zoom_index.saturating_sub(1);
        } else {
            self.zoom_index = (self.zoom_index + 1).min(ZOOM_PRESETS_MS.len() - 1);
        }
        if prev != self.zoom_index {
            let span = self.zoom_ms();
            if self.follow {
                self.cursor_ms = None;
                self.window_end_ms = self.known_latest_ms().unwrap_or_else(now_ms);
            } else if let Some(cursor) = self.cursor_ms {
                self.window_end_ms = cursor.saturating_add(span / 2);
            }
            self.dirty = true;
        }
    }

    pub fn handle_history(&mut self, action: HistoryAction) -> bool {
        match action {
            HistoryAction::CursorLeft => self.step_cursor(-1),
            HistoryAction::CursorRight => self.step_cursor(1),
            HistoryAction::PageLeft => self.step_cursor(-10),
            HistoryAction::PageRight => self.step_cursor(10),
            HistoryAction::ZoomIn => self.zoom(true),
            HistoryAction::ZoomOut => self.zoom(false),
            HistoryAction::RangeStart => {
                if let Some(c) = self.cursor_ms.or_else(|| self.known_latest_ms()) {
                    let anchor = self.bucket_bounds_for(c).map_or(c, |(s, _)| s);
                    self.range_start_ms = Some(anchor);
                    self.cursor_ms = Some(c);
                    self.follow = false;
                    self.dirty = true;
                }
            }
            HistoryAction::RangeEnd => {
                if let Some(c) = self.cursor_ms.or_else(|| self.known_latest_ms()) {
                    let anchor = self.bucket_bounds_for(c).map_or(c, |(_, e)| e);
                    self.range_end_ms = Some(anchor);
                    self.cursor_ms = Some(c);
                    self.follow = false;
                    self.dirty = true;
                }
            }
            HistoryAction::ClearRange => {
                if self.has_range() {
                    self.range_start_ms = None;
                    self.range_end_ms = None;
                    self.dirty = true;
                } else {
                    return false;
                }
            }
            HistoryAction::FollowLatest => {
                self.follow = true;
                self.cursor_ms = None;
                self.range_start_ms = None;
                self.range_end_ms = None;
                self.window_end_ms = self.known_latest_ms().unwrap_or_else(now_ms);
                self.dirty = true;
            }
            HistoryAction::NextMetric => {
                let next = self.metric.next();
                self.handle_history(HistoryAction::SelectMetric(next));
            }
            HistoryAction::PrevMetric => {
                let prev = self.metric.prev();
                self.handle_history(HistoryAction::SelectMetric(prev));
            }
            HistoryAction::SelectMetric(metric) => {
                if self.metric != metric {
                    self.metric = metric;
                    self.table_state.select(Some(0));
                    self.dirty = true;
                }
            }
        }
        true
    }

    fn move_process_selection(&mut self, delta: isize) {
        let len = self.sorted_processes().len();
        if len == 0 {
            self.table_state.select(None);
            return;
        }
        let cur = self.table_state.selected().unwrap_or(0) as isize;
        let next = (cur + delta).clamp(0, len.saturating_sub(1) as isize) as usize;
        self.table_state.select(Some(next));
    }
}

impl Page for HistoryPage {
    fn input(&self) -> crate::ui::PageInput<'_> {
        crate::ui::PageInput::new(&self.shortcuts, crate::config::keys::Focus::History)
    }

    fn mouse(&mut self, event: crossterm::event::MouseEvent) -> bool {
        use crossterm::event::{MouseButton::Left, MouseEventKind};
        if self.shortcuts.advance(event) {
            return true;
        }
        let pos = (event.column, event.row).into();
        match event.kind {
            MouseEventKind::Down(Left) => {
                for (metric, area) in self.metric_areas {
                    if !area.is_empty() && area.contains(pos) {
                        self.handle_history(HistoryAction::SelectMetric(metric));
                        return true;
                    }
                }
                if !self.chart_area.is_empty() && self.chart_area.contains(pos) {
                    let col = f64::from(event.column - self.chart_area.x) + 0.5;
                    let rel = (col / f64::from(self.chart_area.width.max(1))).clamp(0.0, 1.0);
                    let (start, end) = self.window_bounds();
                    let target = start + ((end - start) as f64 * rel).round() as i64;
                    self.follow = false;
                    self.cursor_ms = Some(target);
                    self.dirty = true;
                    return true;
                }
                if !self.table_area.is_empty() && self.table_area.contains(pos) {
                    let offset = self.table_state.offset();
                    let row_in_body = event.row.saturating_sub(self.table_area.y + 1) as usize;
                    let len = self.sorted_processes().len();
                    if len > 0 && event.row > self.table_area.y {
                        self.table_state
                            .select(Some((offset + row_in_body).min(len - 1)));
                    }
                    return true;
                }
                false
            }
            MouseEventKind::ScrollUp => {
                if self.chart_area.contains(pos) {
                    self.zoom(true);
                } else {
                    self.move_process_selection(-3);
                }
                true
            }
            MouseEventKind::ScrollDown => {
                if self.chart_area.contains(pos) {
                    self.zoom(false);
                } else {
                    self.move_process_selection(3);
                }
                true
            }
            _ => false,
        }
    }

    fn handle(&mut self, action: PageAction, _ctx: &PageCtx<'_>) -> Option<PageIntent> {
        match action {
            PageAction::History(ha) => {
                self.handle_history(ha);
            }
            PageAction::Up => self.move_process_selection(-1),
            PageAction::Down => self.move_process_selection(1),
            PageAction::PageUp => self.move_process_selection(-10),
            PageAction::PageDown => self.move_process_selection(10),
            PageAction::Home => {
                if !self.sorted_processes().is_empty() {
                    self.table_state.select(Some(0));
                }
            }
            PageAction::End => {
                let len = self.sorted_processes().len();
                if len > 0 {
                    self.table_state.select(Some(len - 1));
                }
            }
            _ => {}
        }
        None
    }

    fn draw(&mut self, frame: &mut ratatui::Frame<'_>, ctx: &PageCtx<'_>) {
        self.render(frame, ctx);
    }
}
