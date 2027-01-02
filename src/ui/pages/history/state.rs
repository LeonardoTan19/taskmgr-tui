use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap, HashSet},
    time::{SystemTime, UNIX_EPOCH},
};

use ratatui::{layout::Rect, widgets::TableState};

use crate::{
    common::clean_name,
    history::{
        HistoryStatus, MetricKind, OverlayTarget, ProcessGroupStats, ProcessSnapshotRow,
        QueryRequest, QueryResponse, ZOOM_PRESETS_MS,
    },
    query::field::{Accessor, Field, Searchable},
    ui::{
        Page, PageAction, PageCtx, PageIntent,
        widgets::{filter::FilterState, input::Regions, scroll::ScrollArea},
    },
};

impl Searchable for ProcessSnapshotRow {
    const FIELDS: &'static [Field<Self>] = &[
        Field::new(
            "name",
            Accessor::Text(|r| Some(Cow::Borrowed(r.name.as_str()))),
        ),
        Field::new("pid", Accessor::Identifier(|r| Some(r.pid))),
        Field::new(
            "cpu",
            Accessor::Percent(|r| r.cpu_peak.or(r.cpu_avg).map(|v| v as f32)),
        ),
        Field::<Self>::new(
            "memory",
            Accessor::Bytes(|r| r.memory_peak.map(|v| v.max(0.0) as u64)),
        )
        .aliases(&["mem"]),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryAction {
    CursorLeft,
    CursorRight,
    PageLeft,
    PageRight,
    ZoomIn,
    ZoomOut,
    ZoomSelection,
    RangeStart,
    RangeEnd,
    ClearRange,
    FollowLatest,
    NextMetric,
    PrevMetric,
    SelectMetric(MetricKind),
    ToggleGroup,
    ToggleOverlay,
}

#[derive(Clone, Debug)]
pub(super) enum DisplayProcessRow {
    Instance {
        row: ProcessSnapshotRow,
        indented: bool,
    },
    Group {
        name: String,
        count: usize,
        expanded: bool,
        cpu_avg: Option<f64>,
        cpu_peak: Option<f64>,
        memory_peak: Option<f64>,
        disk_bps: Option<f64>,
        disk_bytes_est: u64,
        network_bps: Option<f64>,
        network_bytes_est: u64,
        network_partial: bool,
        gpu_avg: Option<f64>,
        recorded_ms: u64,
        partial: bool,
        all_exited: bool,
    },
}

#[derive(Clone, Copy, Debug)]
struct ChartDrag {
    start_col: u16,
    start_ms: i64,
    last_col: u16,
    dragged: bool,
}

pub struct HistoryPage {
    pub metric: MetricKind,
    /// Index into `ZOOM_PRESETS_MS` (default 1 = 15 minutes).
    pub zoom_index: usize,
    /// Optional custom viewport span set by `ZoomSelection`; cleared on preset zoom or FollowLatest.
    pub custom_span_ms: Option<i64>,
    pub follow: bool,
    pub cursor_ms: Option<i64>,
    pub window_end_ms: i64,
    pub range_start_ms: Option<i64>,
    pub range_end_ms: Option<i64>,
    pub plot_buckets: usize,
    pub status: HistoryStatus,
    pub response: Option<QueryResponse>,
    pub table_state: TableState,
    pub filter: FilterState<ProcessSnapshotRow>,
    pub group_by_name: bool,
    pub expanded_groups: HashSet<String>,
    pub overlay: Option<OverlayTarget>,
    pub(super) shortcuts: crate::ui::widgets::shortcuts::Shortcuts,
    pub(super) scroll: ScrollArea,
    pub(super) metric_areas: [(MetricKind, Rect); 5],
    pub(super) header_metric_areas: Vec<(Rect, MetricKind)>,
    pub(super) name_col_x: Option<u16>,
    pub(super) chart_area: Rect,
    pub(super) table_area: Rect,
    chart_drag: Option<ChartDrag>,
    pub(super) dirty: bool,
    pub(super) last_query_ms: i64,
    /// Last request sequence assigned by `HistoryService::request_query`.
    pub(super) pending_seq: u64,
    /// True while a query with `pending_seq` has not yet returned a response.
    pub(super) in_flight: bool,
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
            custom_span_ms: None,
            follow: true,
            cursor_ms: None,
            window_end_ms: now_ms(),
            range_start_ms: None,
            range_end_ms: None,
            plot_buckets: 60,
            status: HistoryStatus::default(),
            response: None,
            table_state: TableState::default(),
            filter: FilterState::default(),
            group_by_name: false,
            expanded_groups: HashSet::new(),
            overlay: None,
            shortcuts: Default::default(),
            scroll: ScrollArea::default(),
            metric_areas: [(MetricKind::Cpu, Rect::default()); 5],
            header_metric_areas: Vec::new(),
            name_col_x: None,
            chart_area: Rect::default(),
            table_area: Rect::default(),
            chart_drag: None,
            dirty: true,
            last_query_ms: 0,
            pending_seq: 0,
            in_flight: false,
        }
    }
}

impl HistoryPage {
    pub fn zoom_ms(&self) -> i64 {
        self.custom_span_ms
            .unwrap_or_else(|| ZOOM_PRESETS_MS[self.zoom_index.min(ZOOM_PRESETS_MS.len() - 1)])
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
        if self.follow {
            self.custom_span_ms = None;
            self.cursor_ms = None;
            self.window_end_ms = self.known_latest_ms().unwrap_or_else(now_ms);
        }
        self.chart_drag = None;
        self.in_flight = false;
        self.dirty = true;
    }

    /// Drops cached chart buckets and process rows after leaving the History
    /// tab to keep idle memory footprint low while preserving user preferences.
    pub fn release_cached_response(&mut self) {
        self.chart_drag = None;
        self.in_flight = false;
        if self.response.take().is_some() {
            self.dirty = true;
        }
    }

    pub fn force_refresh(&mut self) {
        if self.follow {
            self.window_end_ms = self.known_latest_ms().unwrap_or_else(now_ms);
        }
        self.dirty = true;
    }

    pub fn set_status(&mut self, status: HistoryStatus) {
        let range_changed = self.status.range_end_ms != status.range_end_ms
            || self.status.range_start_ms != status.range_start_ms;
        self.status = status;
        if range_changed
            && self
                .response
                .as_ref()
                .is_none_or(|r| r.chart.iter().all(|b| b.count == 0))
        {
            self.dirty = true;
        }
    }

    /// Records the sequence assigned by `HistoryService::request_query`.
    pub fn mark_query_sent(&mut self, seq: u64) {
        self.pending_seq = seq;
        self.in_flight = true;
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
        self.in_flight = false;
        // If we opened Follow mode before discovering the DB's latest timestamp
        // and queried an empty future window, snap directly to `latest_ms`.
        let snap_to_latest = self.follow
            && resp.chart.iter().all(|b| b.count == 0)
            && resp.latest_ms.is_some_and(|latest| latest < resp.start_ms);
        if snap_to_latest && let Some(latest) = resp.latest_ms {
            self.window_end_ms = latest;
            self.dirty = true;
        }
        self.response = Some(resp);
        let len = self.display_rows().len();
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
        // Refresh at 1s for 5m/15m live views and 5s for >=1h windows,
        // without canceling an already in-flight query.
        let refresh_ms = if self.zoom_ms() <= 900_000 {
            1_000
        } else {
            5_000
        };
        let refresh_due = self.follow
            && !self.in_flight
            && now_wall_ms.saturating_sub(self.last_query_ms) >= refresh_ms;
        if !self.dirty && !force && !refresh_due {
            return None;
        }
        self.dirty = false;
        self.last_query_ms = now_wall_ms;
        if self.follow {
            self.window_end_ms = self.known_latest_ms().unwrap_or(now_wall_ms);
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
            overlay: self.overlay.clone(),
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
        let filtered = !self.filter.is_empty();
        let mut rows: Vec<&ProcessSnapshotRow> = slice
            .iter()
            .filter(|r| !filtered || self.filter.matches(r))
            .collect();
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

    pub fn total_process_count(&self) -> usize {
        self.response.as_ref().map_or(0, |r| {
            if let Some(iv) = &r.interval {
                iv.processes.len()
            } else if let Some(snap) = &r.snapshot {
                snap.processes.len()
            } else {
                0
            }
        })
    }

    pub fn total_group_count(&self) -> usize {
        let Some(resp) = self.response.as_ref() else {
            return 0;
        };
        if let Some(iv) = &resp.interval {
            if !iv.process_groups.is_empty() {
                return iv.process_groups.len();
            }
            let names: HashSet<_> = iv.processes.iter().map(|p| clean_name(&p.name)).collect();
            names.len()
        } else if let Some(snap) = &resp.snapshot {
            let names: HashSet<_> = snap.processes.iter().map(|p| clean_name(&p.name)).collect();
            names.len()
        } else {
            0
        }
    }

    pub fn matched_group_count(&self) -> usize {
        let names: HashSet<_> = self
            .sorted_processes()
            .into_iter()
            .map(|p| clean_name(&p.name))
            .collect();
        names.len()
    }

    pub(super) fn display_rows(&self) -> Vec<DisplayProcessRow> {
        let rows = self.sorted_processes();
        if !self.group_by_name {
            return rows
                .into_iter()
                .map(|r| DisplayProcessRow::Instance {
                    row: r.clone(),
                    indented: false,
                })
                .collect();
        }

        let mut grouped: BTreeMap<String, Vec<&ProcessSnapshotRow>> = BTreeMap::new();
        for row in rows {
            let key = clean_name(&row.name).into_owned();
            grouped.entry(key).or_default().push(row);
        }

        let concurrent_groups: HashMap<&str, &ProcessGroupStats> = self
            .response
            .as_ref()
            .and_then(|r| r.interval.as_ref())
            .map(|iv| {
                iv.process_groups
                    .iter()
                    .map(|g| (g.name.as_str(), g))
                    .collect()
            })
            .unwrap_or_default();

        let metric = self.metric;
        let is_interval = self.response.as_ref().is_some_and(|r| r.interval.is_some());
        let sum_opt = |acc: Option<f64>, v: Option<f64>| match (acc, v) {
            (Some(a), Some(b)) => Some(a + b),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        let cap_opt = |val: Option<f64>, cap: Option<f64>| match (val, cap) {
            (Some(v), Some(c)) => Some(v.min(c)),
            (v, _) => v,
        };

        let mut entries: Vec<(f64, String, Vec<&ProcessSnapshotRow>, DisplayProcessRow)> = grouped
            .into_iter()
            .map(|(name, members)| {
                if members.len() == 1 {
                    let r = members[0];
                    let sort_val = match metric {
                        MetricKind::Cpu => r.cpu_peak.or(r.cpu_avg).unwrap_or(-1.0),
                        MetricKind::Memory => r.memory_peak.unwrap_or(-1.0),
                        MetricKind::Disk => {
                            if is_interval {
                                r.disk_bytes_est as f64
                            } else {
                                r.disk_bps.unwrap_or(-1.0)
                            }
                        }
                        MetricKind::Network => {
                            if is_interval {
                                r.network_bytes_est as f64
                            } else {
                                r.network_bps.unwrap_or(-1.0)
                            }
                        }
                        MetricKind::Gpu => r.gpu_avg.unwrap_or(-1.0),
                    };
                    return (
                        sort_val,
                        name,
                        Vec::new(),
                        DisplayProcessRow::Instance {
                            row: r.clone(),
                            indented: false,
                        },
                    );
                }

                let (
                    count,
                    cpu_avg,
                    cpu_peak,
                    memory_peak,
                    disk_bps,
                    disk_bytes_est,
                    network_bps,
                    network_bytes_est,
                    network_partial,
                    gpu_avg,
                    recorded_ms,
                    partial,
                    all_exited,
                ) = if let Some(g) = concurrent_groups.get(name.as_str())
                    && members.len() >= g.total_instances
                {
                    (
                        g.max_concurrent,
                        g.cpu_avg,
                        g.cpu_peak,
                        g.memory_peak,
                        g.disk_bps,
                        g.disk_bytes_est,
                        g.network_bps,
                        g.network_bytes_est,
                        g.network_partial,
                        g.gpu_avg,
                        g.recorded_ms,
                        g.partial,
                        g.all_exited,
                    )
                } else {
                    let mut cpu_avg = None;
                    let mut cpu_peak = None;
                    let mut memory_peak = None;
                    let mut disk_bps = None;
                    let mut disk_bytes_est = 0u64;
                    let mut network_bps = None;
                    let mut network_bytes_est = 0u64;
                    let mut network_partial = false;
                    let mut gpu_avg = None;
                    let mut recorded_ms = 0u64;
                    let mut partial = false;
                    let mut all_exited = true;

                    for m in &members {
                        cpu_avg = sum_opt(cpu_avg, m.cpu_avg);
                        cpu_peak = sum_opt(cpu_peak, m.cpu_peak);
                        memory_peak = sum_opt(memory_peak, m.memory_peak);
                        disk_bps = sum_opt(disk_bps, m.disk_bps);
                        disk_bytes_est = disk_bytes_est.saturating_add(m.disk_bytes_est);
                        network_bps = sum_opt(network_bps, m.network_bps);
                        network_bytes_est = network_bytes_est.saturating_add(m.network_bytes_est);
                        network_partial |= m.network_partial;
                        gpu_avg = sum_opt(gpu_avg, m.gpu_avg);
                        recorded_ms = recorded_ms.max(m.recorded_ms);
                        partial |= m.partial;
                        all_exited &= m.exited;
                    }

                    // If a filter narrowed the group to a strict subset, bound
                    // its count and peaks by the interval's true concurrent ceiling.
                    if let Some(g) = concurrent_groups.get(name.as_str()) {
                        (
                            members.len().min(g.max_concurrent).max(1),
                            cap_opt(cpu_avg, g.cpu_peak),
                            cap_opt(cpu_peak, g.cpu_peak),
                            cap_opt(memory_peak, g.memory_peak),
                            disk_bps,
                            disk_bytes_est.min(g.disk_bytes_est),
                            network_bps,
                            network_bytes_est.min(g.network_bytes_est),
                            network_partial,
                            gpu_avg,
                            recorded_ms.min(g.recorded_ms),
                            partial,
                            all_exited,
                        )
                    } else {
                        (
                            members.len(),
                            cpu_avg,
                            cpu_peak,
                            memory_peak,
                            disk_bps,
                            disk_bytes_est,
                            network_bps,
                            network_bytes_est,
                            network_partial,
                            gpu_avg,
                            recorded_ms,
                            partial,
                            all_exited,
                        )
                    }
                };

                let sort_val = match metric {
                    MetricKind::Cpu => cpu_peak.or(cpu_avg).unwrap_or(-1.0),
                    MetricKind::Memory => memory_peak.unwrap_or(-1.0),
                    MetricKind::Disk => {
                        if is_interval {
                            disk_bytes_est as f64
                        } else {
                            disk_bps.unwrap_or(-1.0)
                        }
                    }
                    MetricKind::Network => {
                        if is_interval {
                            network_bytes_est as f64
                        } else {
                            network_bps.unwrap_or(-1.0)
                        }
                    }
                    MetricKind::Gpu => gpu_avg.unwrap_or(-1.0),
                };
                let expanded = self.expanded_groups.contains(&name);
                let head = DisplayProcessRow::Group {
                    name: name.clone(),
                    count,
                    expanded,
                    cpu_avg,
                    cpu_peak,
                    memory_peak,
                    disk_bps,
                    disk_bytes_est,
                    network_bps,
                    network_bytes_est,
                    network_partial,
                    gpu_avg,
                    recorded_ms,
                    partial,
                    all_exited,
                };
                let children = if expanded { members } else { Vec::new() };
                (sort_val, name, children, head)
            })
            .collect();

        entries.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        let mut out = Vec::with_capacity(entries.len());
        for (_, _, children, head) in entries {
            out.push(head);
            for child in children {
                out.push(DisplayProcessRow::Instance {
                    row: child.clone(),
                    indented: true,
                });
            }
        }
        out
    }

    pub fn selected_is_group(&self) -> bool {
        let rows = self.display_rows();
        let idx = self.table_state.selected().unwrap_or(0);
        matches!(rows.get(idx), Some(DisplayProcessRow::Group { .. }))
    }

    pub fn toggle_selected_group(&mut self) -> bool {
        let rows = self.display_rows();
        let idx = self.table_state.selected().unwrap_or(0);
        if let Some(DisplayProcessRow::Group { name, .. }) = rows.get(idx) {
            if !self.expanded_groups.remove(name) {
                self.expanded_groups.insert(name.clone());
            }
            return true;
        }
        false
    }

    pub fn selected_overlay_target(&self) -> Option<OverlayTarget> {
        let rows = self.display_rows();
        let idx = self.table_state.selected().unwrap_or(0);
        match rows.get(idx)? {
            DisplayProcessRow::Instance { row, .. } => Some(OverlayTarget::Instance {
                key: row.instance_key.clone(),
                name: clean_name(&row.name).into_owned(),
            }),
            DisplayProcessRow::Group { name, .. } => {
                Some(OverlayTarget::Program { name: name.clone() })
            }
        }
    }

    pub fn selected_process_for_jump(&self) -> Option<ProcessSnapshotRow> {
        let rows = self.display_rows();
        let idx = self.table_state.selected().unwrap_or(0);
        match rows.get(idx) {
            Some(DisplayProcessRow::Instance { row, .. }) => Some(row.clone()),
            _ => None,
        }
    }

    pub(super) fn bucket_bounds_for(&self, cursor: i64) -> Option<(i64, i64)> {
        if let Some(resp) = &self.response
            && !resp.chart.is_empty()
        {
            let idx = resp.chart.partition_point(|b| b.end_ms <= cursor);
            let bucket = resp.chart.get(idx).or_else(|| resp.chart.last())?;
            if cursor >= bucket.start_ms && cursor <= bucket.end_ms {
                return Some((bucket.start_ms, bucket.end_ms));
            }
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
        let step = self
            .response
            .as_ref()
            .and_then(|r| r.chart.first())
            .map(|b| (b.end_ms - b.start_ms).max(1_000))
            .unwrap_or_else(|| ((end - start) / self.plot_buckets.max(10) as i64).max(1_000));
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

    /// Sample the column center for both rendering and mouse input.
    pub(super) fn chart_time_at(&self, column: u16) -> i64 {
        let col = f64::from(column.saturating_sub(self.chart_area.x)) + 0.5;
        let rel = (col / f64::from(self.chart_area.width.max(1))).clamp(0.0, 1.0);
        let (start, end) = self.window_bounds();
        start + ((end - start) as f64 * rel).floor() as i64
    }

    pub fn zoom(&mut self, zoom_in: bool) {
        self.zoom_around(zoom_in, None);
    }

    /// Zooms the viewport while preserving the anchor's relative screen position
    /// (matching Argus's ratio-preserving zoom) and clamping the right edge to
    /// the latest known timestamp so zooming out never creates empty future space.
    pub fn zoom_around(&mut self, zoom_in: bool, anchor_override: Option<i64>) {
        let prev_span = self.zoom_ms();
        let (old_start, old_end) = self.window_bounds();
        if let Some(custom) = self.custom_span_ms.take() {
            // Step naturally from a custom span into the next smaller or larger preset.
            self.zoom_index = if zoom_in {
                ZOOM_PRESETS_MS
                    .iter()
                    .rposition(|&p| p < custom)
                    .unwrap_or(0)
            } else {
                ZOOM_PRESETS_MS
                    .iter()
                    .position(|&p| p > custom)
                    .unwrap_or(ZOOM_PRESETS_MS.len() - 1)
            };
        } else if zoom_in {
            self.zoom_index = self.zoom_index.saturating_sub(1);
        } else {
            self.zoom_index = (self.zoom_index + 1).min(ZOOM_PRESETS_MS.len() - 1);
        }
        let new_span = self.zoom_ms();
        if new_span != prev_span {
            if self.follow && anchor_override.is_none() {
                self.cursor_ms = None;
                self.window_end_ms = self.known_latest_ms().unwrap_or_else(now_ms);
            } else {
                let anchor = anchor_override
                    .or_else(|| self.active_range().map(|(a, b)| a + (b - a) / 2))
                    .or(self.cursor_ms)
                    .unwrap_or_else(|| old_start + (old_end - old_start) / 2);
                let old_span = (old_end - old_start).max(1) as f64;
                let ratio = ((anchor.clamp(old_start, old_end) - old_start) as f64 / old_span)
                    .clamp(0.0, 1.0);
                let new_start = anchor.saturating_sub((new_span as f64 * ratio).round() as i64);
                let mut new_end = new_start.saturating_add(new_span);

                let max_end = self.known_latest_ms().unwrap_or_else(now_ms).max(anchor);
                if new_end > max_end {
                    new_end = max_end;
                }
                if let Some(earliest) = self.known_earliest_ms() {
                    let clamped_start = new_end.saturating_sub(new_span);
                    if clamped_start < earliest && earliest.saturating_add(new_span) <= max_end {
                        new_end = earliest.saturating_add(new_span);
                    }
                }
                if anchor < new_end.saturating_sub(new_span) {
                    new_end = anchor.saturating_add(new_span);
                } else if anchor > new_end {
                    new_end = anchor;
                }
                self.window_end_ms = new_end;
            }
            self.dirty = true;
        }
    }

    /// Fits the viewport tightly to the active `[` / `]` selection range (matching
    /// Argus's `zoom_selection`), clearing the overlay highlight so the window
    /// overview aggregates the focused span cleanly.
    pub fn zoom_selection(&mut self) -> bool {
        let Some((rs, re)) = self.active_range() else {
            return false;
        };
        const MIN_CUSTOM_SPAN_MS: i64 = 5_000;
        let (mut start, mut end) = (rs, re);
        if end.saturating_sub(start) < MIN_CUSTOM_SPAN_MS {
            let mid = start + (end - start) / 2;
            start = mid.saturating_sub(MIN_CUSTOM_SPAN_MS / 2);
            end = start.saturating_add(MIN_CUSTOM_SPAN_MS);
        }
        let span = (end - start).max(MIN_CUSTOM_SPAN_MS);
        if let Some(latest) = self.known_latest_ms()
            && end > latest
        {
            end = latest;
        }
        self.follow = false;
        self.custom_span_ms = Some(span);
        self.window_end_ms = end;
        self.range_start_ms = None;
        self.range_end_ms = None;
        self.cursor_ms = None;
        self.chart_drag = None;
        self.dirty = true;
        true
    }

    pub fn handle_history(&mut self, action: HistoryAction) -> bool {
        match action {
            HistoryAction::CursorLeft => self.step_cursor(-1),
            HistoryAction::CursorRight => self.step_cursor(1),
            HistoryAction::PageLeft => self.step_cursor(-10),
            HistoryAction::PageRight => self.step_cursor(10),
            HistoryAction::ZoomIn => self.zoom(true),
            HistoryAction::ZoomOut => self.zoom(false),
            HistoryAction::ZoomSelection => return self.zoom_selection(),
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
                    self.chart_drag = None;
                    self.dirty = true;
                } else {
                    return false;
                }
            }
            HistoryAction::FollowLatest => {
                self.follow = true;
                self.custom_span_ms = None;
                self.cursor_ms = None;
                self.range_start_ms = None;
                self.range_end_ms = None;
                self.chart_drag = None;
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
            HistoryAction::ToggleGroup => {
                self.group_by_name = !self.group_by_name;
                self.expanded_groups.clear();
                let len = self.display_rows().len();
                self.table_state.select((len > 0).then_some(0));
            }
            HistoryAction::ToggleOverlay => {
                if let Some(target) = self.selected_overlay_target() {
                    if self.overlay.as_ref() == Some(&target) {
                        self.overlay = None;
                    } else {
                        self.overlay = Some(target);
                    }
                    self.dirty = true;
                } else if self.overlay.take().is_some() {
                    self.dirty = true;
                }
            }
        }
        true
    }

    fn move_process_selection(&mut self, delta: isize) {
        let len = self.display_rows().len();
        if len == 0 {
            self.table_state.select(None);
            return;
        }
        let cur = self.table_state.selected().unwrap_or(0) as isize;
        let next = (cur + delta).clamp(0, len.saturating_sub(1) as isize) as usize;
        self.table_state.select(Some(next));
    }
}

impl Regions for HistoryPage {
    fn at(&self, x: u16, y: u16) -> Option<Rect> {
        let pos = (x, y).into();
        for (_, area) in self.metric_areas {
            if !area.is_empty() && area.contains(pos) {
                return Some(area);
            }
        }
        if let Some((_, area)) = crate::ui::widgets::input::region(&self.header_metric_areas, x, y)
        {
            return Some(area);
        }
        let plot = self.chart_area;
        if plot.contains(pos) {
            let (start, end) = self.bucket_bounds_for(self.chart_time_at(x))?;
            // Match the column centers used to draw the bucket, clipped to the plot.
            let mut left = x;
            let mut right = x + 1;
            while left > plot.x && self.chart_time_at(left - 1) >= start {
                left -= 1;
            }
            while right < plot.right() && self.chart_time_at(right) < end {
                right += 1;
            }
            return Some(Rect::new(left, plot.y, right - left, plot.height));
        }
        None
    }
}

impl Page for HistoryPage {
    fn input(&self) -> crate::ui::PageInput<'_> {
        crate::ui::PageInput {
            editing: self.filter.draft.is_some(),
            scroll: Some(&self.scroll),
            header_row: (!self.header_metric_areas.is_empty()).then_some(self.table_area.y),
            regions: Some(self),
            ..crate::ui::PageInput::new(&self.shortcuts, crate::config::keys::Focus::History)
        }
    }

    fn mouse(&mut self, event: crossterm::event::MouseEvent) -> bool {
        use crossterm::event::{MouseButton::Left, MouseEventKind};
        if self.shortcuts.advance(event) {
            self.chart_drag = None;
            return true;
        }
        let pos = (event.column, event.row).into();
        let current = self.table_state.selected().unwrap_or(0);
        match event.kind {
            MouseEventKind::Down(Left) => {
                self.chart_drag = None;
                for (metric, area) in self.metric_areas {
                    if !area.is_empty() && area.contains(pos) {
                        self.handle_history(HistoryAction::SelectMetric(metric));
                        return true;
                    }
                }
                if let Some((i, _)) = crate::ui::widgets::input::region(
                    &self.header_metric_areas,
                    event.column,
                    event.row,
                ) {
                    let metric = self.header_metric_areas[i].1;
                    self.handle_history(HistoryAction::SelectMetric(metric));
                    return true;
                }
                if !self.chart_area.is_empty() && self.chart_area.contains(pos) {
                    let target = self.chart_time_at(event.column);
                    self.follow = false;
                    self.cursor_ms = Some(target);
                    self.chart_drag = Some(ChartDrag {
                        start_col: event.column,
                        start_ms: target,
                        last_col: event.column,
                        dragged: false,
                    });
                    self.dirty = true;
                    return true;
                }
                if let Some(hit) = self.scroll.hit(event, current) {
                    *self.table_state.offset_mut() = hit.offset;
                    self.table_state.select(Some(hit.index));
                    if hit.clicked
                        && let Some(name_x) = self.name_col_x
                        && (name_x..name_x.saturating_add(2)).contains(&event.column)
                        && matches!(
                            self.display_rows().get(hit.index),
                            Some(DisplayProcessRow::Group { .. })
                        )
                    {
                        self.toggle_selected_group();
                    }
                    return true;
                }
                false
            }
            MouseEventKind::Drag(Left) => {
                if let Some(mut drag) = self.chart_drag {
                    if self.chart_area.is_empty() {
                        self.chart_drag = None;
                        return false;
                    }
                    let col = event
                        .column
                        .clamp(self.chart_area.x, self.chart_area.right().saturating_sub(1));
                    if (!drag.dragged && col == drag.start_col)
                        || (drag.dragged && col == drag.last_col)
                    {
                        return false;
                    }
                    drag.dragged = true;
                    drag.last_col = col;
                    self.chart_drag = Some(drag);
                    let target = self.chart_time_at(col);
                    let (a, b) = (drag.start_ms.min(target), drag.start_ms.max(target));
                    let rs = self.bucket_bounds_for(a).map_or(a, |(s, _)| s);
                    let re = self.bucket_bounds_for(b).map_or(b, |(_, e)| e);
                    self.range_start_ms = Some(rs);
                    self.range_end_ms = Some(re);
                    self.cursor_ms = Some(target);
                    self.follow = false;
                    self.dirty = true;
                    return true;
                }
                if let Some(hit) = self.scroll.hit(event, current) {
                    *self.table_state.offset_mut() = hit.offset;
                    self.table_state.select(Some(hit.index));
                    return true;
                }
                false
            }
            MouseEventKind::Up(Left) => {
                self.chart_drag = None;
                let _ = self.scroll.hit(event, current);
                false
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let up = event.kind == MouseEventKind::ScrollUp;
                if self
                    .metric_areas
                    .iter()
                    .any(|(_, a)| !a.is_empty() && a.contains(pos))
                {
                    let action = if up {
                        HistoryAction::PrevMetric
                    } else {
                        HistoryAction::NextMetric
                    };
                    self.handle_history(action);
                    return true;
                }
                if !self.chart_area.is_empty() && self.chart_area.contains(pos) {
                    let anchor = (!self.follow).then(|| self.chart_time_at(event.column));
                    self.zoom_around(up, anchor);
                    return true;
                }
                if let Some(hit) = self.scroll.hit(event, current) {
                    *self.table_state.offset_mut() = hit.offset;
                    self.table_state.select(Some(hit.index));
                    return true;
                }
                if !self.table_area.is_empty()
                    && self.table_area.contains(pos)
                    && event.row == self.table_area.y
                    && !self.display_rows().is_empty()
                {
                    self.move_process_selection(if up { -3 } else { 3 });
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    fn handle(&mut self, action: PageAction, _ctx: &PageCtx<'_>) -> Option<PageIntent> {
        match action {
            PageAction::Filter(fa) => {
                if self.filter.update(fa) {
                    let len = self.display_rows().len();
                    if len == 0 {
                        self.table_state.select(None);
                    } else {
                        self.table_state.select(Some(0));
                    }
                }
            }
            PageAction::History(ha) => {
                self.handle_history(ha);
            }
            PageAction::Up => self.move_process_selection(-1),
            PageAction::Down => self.move_process_selection(1),
            PageAction::PageUp => self.move_process_selection(-10),
            PageAction::PageDown => self.move_process_selection(10),
            PageAction::Home => {
                if !self.display_rows().is_empty() {
                    self.table_state.select(Some(0));
                }
            }
            PageAction::End => {
                let len = self.display_rows().len();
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
