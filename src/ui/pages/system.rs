use super::storage::{DiskTree, Expanded, Group};
use super::{
    Page, PageCtx, Tab,
    page::{PageAction, PageIntent},
    performance::Category,
};
use crate::{
    collect::{SampleState, Snapshot},
    common::{bytes, clean_name},
    config::keys::{Binding, Focus},
    core::SourceError,
    i18n::tr,
    ui::{
        PageInput, layout,
        theme::palette,
        widgets::{
            footer::Footer, scroll::ScrollArea, selection, shortcuts::Shortcuts, status_bar, tabs,
        },
    },
};
use crossterm::event::MouseEvent;
use ratatui::{Frame, layout::Rect, style::Stylize, text::Line};

#[derive(Default)]
pub(super) struct SystemPage {
    shortcuts: Shortcuts,
    expanded: Expanded,
    topology_open: bool,
    scroll: ScrollArea,
    rows: Vec<Row>,
    selected: usize,
    offset: usize,
    height: usize,
}

#[derive(Clone, PartialEq)]
enum Section {
    Topology,
    Storage(Group),
}

struct Row {
    label: &'static str,
    value: String,
    // Byte length of the tree decoration preceding the field value.
    prefix_len: usize,
    category: Option<Category>,
    id: Option<String>,
    group: Option<Section>,
    removed: bool,
}

fn field<T: ToString>(value: &Result<T, SourceError>) -> String {
    value
        .as_ref()
        .map_or_else(ToString::to_string, ToString::to_string)
}

fn missing(state: SampleState) -> String {
    match state {
        SampleState::Failed(error) => error.to_string(),
        SampleState::Stopped => tr("sampling.stopped").into(),
        SampleState::Ready => tr("system.empty").into(),
        SampleState::Pending => tr("system.pending").into(),
    }
}

fn uptime(seconds: u64) -> String {
    format!(
        "{}{} {:02}:{:02}:{:02}",
        seconds / 86400,
        tr("system.days"),
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60
    )
}

fn rows(s: &Snapshot, expanded: &mut Expanded, topology_open: bool) -> Vec<Row> {
    use Category::*;
    let mut rows = vec![];
    let make = |label, value, category, id: Option<&str>| Row {
        group: None,
        removed: false,
        prefix_len: 0,
        label,
        value,
        category,
        id: id.map(str::to_owned),
    };
    let machine = s.machine.data.as_deref();
    let pending = || missing(s.machine.state);
    rows.push(make(
        tr("system.os"),
        machine.map_or_else(pending, |m| field(&m.os)),
        None,
        None,
    ));
    rows.push(make(
        tr("system.kernel"),
        machine.map_or_else(pending, |m| format!("{} · {}", field(&m.kernel), m.arch)),
        None,
        None,
    ));
    rows.push(make(
        tr("system.environment"),
        machine.map_or_else(pending, |m| match m.environment {
            Err(SourceError::Unavailable) => tr("system.unidentified").into(),
            _ => field(&m.environment),
        }),
        None,
        None,
    ));
    let elapsed = s
        .machine
        .sampled_instant
        .map_or(0, |t| t.elapsed().as_secs());
    rows.push(make(
        tr("system.uptime"),
        machine.map_or_else(pending, |m| {
            m.uptime
                .map_or_else(|e| e.to_string(), |n| uptime(n.saturating_add(elapsed)))
        }),
        None,
        None,
    ));
    rows.push(make(
        "CPU",
        machine.map_or_else(pending, |m| field(&m.processor)),
        Some(Cpu),
        None,
    ));
    let system = s.system.data.as_deref();
    let topology = machine.and_then(|m| m.topology.as_ref().ok());
    let marker = if topology_open { "▾ " } else { "▸ " };
    let sockets = machine.map_or_else(pending, |m| {
        m.topology
            .as_ref()
            .map_or_else(ToString::to_string, |map| format!("{marker}{}", map.len()))
    });
    let mut socket_row = make(tr("system.sockets"), sockets, Some(Cpu), None);
    if topology.is_some() {
        socket_row.group = Some(Section::Topology);
        socket_row.prefix_len = marker.len();
    }
    rows.push(socket_row);
    if topology_open && let Some(sockets) = topology {
        for (socket, cores) in sockets {
            for (core, threads) in cores.iter().enumerate() {
                let ids = threads
                    .iter()
                    .map(usize::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                rows.push(make(
                    tr("system.core"),
                    format!("{socket}/{core} → CPU {ids}"),
                    Some(Cpu),
                    None,
                ));
            }
        }
    }
    rows.push(make(
        tr("system.physical"),
        machine.map_or_else(pending, |m| field(&m.physical)),
        Some(Cpu),
        None,
    ));
    rows.push(make(
        tr("system.logical"),
        system.map_or_else(|| missing(s.system.state), |v| v.cores.len().to_string()),
        Some(Cpu),
        None,
    ));
    rows.push(make(
        tr("performance.memory.label"),
        system.map_or_else(|| missing(s.system.state), |v| bytes(v.memory_total)),
        Some(Memory),
        None,
    ));
    let gpus = s.gpus.data.as_deref().map_or(&[][..], Vec::as_slice);
    if gpus.is_empty() || s.gpus.state != SampleState::Ready {
        rows.push(make("GPU", missing(s.gpus.state), Some(Gpu), None));
    }
    for gpu in gpus {
        let memory = gpu.memory_total.map_or_else(|| "—".into(), bytes);
        rows.push(make(
            "GPU",
            format!("{} · {memory}", gpu.name),
            Some(Gpu),
            Some(&gpu.id),
        ));
    }
    let disks = s.disks.data.as_deref().map_or(&[][..], Vec::as_slice);
    let storage = tr("system.storage");
    if disks.is_empty() || s.disks.state != SampleState::Ready {
        rows.push(make(storage, missing(s.disks.state), Some(Disk), None));
    }
    for entry in DiskTree::new(disks).visible(expanded, false) {
        let mut value = entry.label;
        if let Some(disk) = entry.disk {
            value.push_str(&format!(" · {}", bytes(disk.total)));
            if !disk.layout.filesystem.is_empty() {
                value.push_str(" · ");
                value.push_str(&disk.layout.filesystem);
            }
            if !disk.layout.backing.is_empty() {
                value.push_str(&format!(
                    " · {} {}",
                    tr("performance.disk.backing"),
                    disk.layout.backing.join(", ")
                ));
            }
        }
        let mut row = make(
            storage,
            value,
            Some(Disk),
            entry.disk.map(|disk| disk.id.as_str()),
        );
        row.prefix_len = entry.prefix_len;
        if entry.count > 0 {
            row.group = Some(Section::Storage(
                entry
                    .disk
                    .map_or(Group::Auxiliary, |disk| Group::Device(disk.id.clone())),
            ));
        }
        rows.push(row);
    }
    let nets = s.networks.data.as_deref().map_or(&[][..], Vec::as_slice);
    let network = tr("performance.network.label");
    if nets.is_empty() || s.networks.state != SampleState::Ready {
        rows.push(make(
            network,
            missing(s.networks.state),
            Some(Network),
            None,
        ));
    }
    for net in nets {
        rows.push(make(
            network,
            crate::ui::text::network_label(net),
            Some(Network),
            Some(&net.id),
        ));
    }
    rows
}

impl SystemPage {
    fn toggle(&mut self) {
        if let Some(group) = self.rows.get(self.selected).and_then(|r| r.group.clone()) {
            match group {
                Section::Topology => self.topology_open = !self.topology_open,
                Section::Storage(key) => self.expanded.toggle(key),
            }
        }
    }

    pub(super) fn target(&self) -> Option<(Category, Option<&str>)> {
        let row = self.rows.get(self.selected)?;
        if row.removed || row.group == Some(Section::Storage(Group::Auxiliary)) {
            return None;
        }
        Some((row.category?, row.id.as_deref()))
    }
}

impl Page for SystemPage {
    fn input(&self) -> PageInput<'_> {
        PageInput {
            scroll: Some(&self.scroll),
            ..PageInput::new(&self.shortcuts, Focus::System)
        }
    }
    fn mouse(&mut self, event: MouseEvent) -> bool {
        let Some(hit) = self.scroll.hit(event, self.selected) else {
            return false;
        };
        self.selected = hit.index;
        self.offset = hit.offset;
        if hit.clicked {
            self.toggle();
        }
        true
    }
    fn handle(&mut self, action: PageAction, _: &PageCtx<'_>) -> Option<PageIntent> {
        if action == PageAction::Copy {
            let row = self.rows.get(self.selected)?;
            let value = &row.value[row.prefix_len..];
            return Some(PageIntent::Copy(clean_name(value).into_owned()));
        }
        if action == PageAction::Toggle {
            self.toggle();
        }
        if let Some(i) =
            selection::navigate(action, self.selected, true, self.rows.len(), self.height)
        {
            self.selected = i;
        }
        None
    }
    fn draw(&mut self, frame: &mut Frame<'_>, ctx: &PageCtx<'_>) {
        let area = frame.area();
        let warning = status_bar::health(&ctx.snapshot.system);
        let [title, body, status, keys] = layout::page_regions(
            area,
            ctx.message.is_some() || warning.is_some(),
            ctx.sidebar_collapsed,
        );
        tabs::draw_underlined_title(
            frame,
            title,
            Tab::System,
            ctx,
            format!(" / {}", tr("tabs.system")),
        );
        let mut next = rows(ctx.snapshot, &mut self.expanded, self.topology_open);
        if let Some(old) = self.rows.get(self.selected) {
            if let Some(id) = &old.id {
                if let Some(index) = next
                    .iter()
                    .position(|r| r.category == old.category && r.id.as_ref() == Some(id))
                {
                    self.selected = index;
                } else {
                    // Keep a non-actionable position until the user moves or this ID returns.
                    self.selected = next
                        .iter()
                        .position(|r| r.category == old.category)
                        .unwrap_or_default();
                    let label = next[self.selected].label;
                    next.insert(
                        self.selected,
                        Row {
                            label,
                            value: tr("system.device_removed").into(),
                            prefix_len: 0,
                            category: old.category,
                            id: Some(id.clone()),
                            group: None,
                            removed: true,
                        },
                    );
                }
            } else if old.group == Some(Section::Storage(Group::Auxiliary)) {
                self.selected = next
                    .iter()
                    .position(|r| r.group == old.group)
                    .unwrap_or_default();
            }
        }
        self.selected = self.selected.min(next.len() - 1);
        self.rows = next;
        self.height = body.height.into();
        self.offset = selection::offset(self.offset, self.selected, self.rows.len(), self.height);
        let colors = palette();
        let width = (body.width / 3).clamp(8, 17);
        let mut previous_label = None;
        for (i, row) in self
            .rows
            .iter()
            .enumerate()
            .skip(self.offset)
            .take(self.height)
        {
            let y = body.y + (i - self.offset) as u16;
            let selected = i == self.selected;
            let marker = if selected { "› " } else { "  " };
            let mut line = Line::from(marker);
            let label = row.label.fg(colors.accent).bold();
            let value_column = usize::from(width).max(line.width() + label.width() + 1);
            if previous_label != Some(row.label) {
                line.push_span(label);
            }
            previous_label = Some(row.label);
            let padding = value_column - line.width();
            line.push_span(" ".repeat(padding));
            line.push_span(clean_name(&row.value));
            if selected {
                line = line.bg(colors.selection);
            }
            frame.render_widget(line, Rect::new(body.x, y, body.width.saturating_sub(1), 1));
        }
        self.scroll.draw(frame, body, self.rows.len(), self.offset);
        let can_jump = self.target().is_some();
        Footer {
            status,
            keys,
            warning,
            toolbar: layout::desktop(area).then_some(title),
        }
        .draw(
            frame,
            ctx,
            &mut self.shortcuts,
            String::new,
            &[
                (Binding::SystemCopy, tr("inspector.copy")),
                (Binding::ToggleSystem, tr("performance.actions.charts")),
                (
                    Binding::ShowChart,
                    if can_jump { tr("system.chart") } else { "" },
                ),
                (
                    Binding::SystemToggle,
                    if self.rows[self.selected].group.is_some() {
                        tr("actions.toggle")
                    } else {
                        ""
                    },
                ),
                (Binding::PageUp, tr("actions.page")),
            ],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        core::NetworkInfo,
        ui::{Pages, testing::test_terminal},
    };
    #[test]
    fn repeated_labels_start_at_the_first_visible_device() {
        let mut s = Snapshot::default();
        s.networks.state = SampleState::Ready;
        s.networks.data = Some(
            (0..12)
                .map(|i| NetworkInfo {
                    id: format!("eth{i}"),
                    name: format!("eth{i}"),
                    ..Default::default()
                })
                .collect::<Vec<_>>()
                .into(),
        );
        let mut pages = Pages::default();
        pages.switch_to(crate::core::Domain::System);
        let ctx = PageCtx::read_only(&s);
        let mut term = test_terminal(48, 8);
        pages.show(&mut term, &ctx);
        pages.handle(PageAction::End, &ctx);
        pages.show(&mut term, &ctx);
        let screen = term.backend().to_string();
        let devices: Vec<_> = screen.lines().filter(|line| line.contains("eth")).collect();
        assert!(devices.len() >= 2);
        assert!(!devices[0].contains("eth0"));
        let label = tr("performance.network.label");
        assert!(devices[0].contains(label));
        assert!(devices[1..].iter().all(|line| !line.contains(label)));
    }

    #[test]
    fn device_identity_survives_reorder_jump_and_back() {
        let mut pages = Pages::default();
        pages.switch_to(crate::core::Domain::System);
        let mut term = test_terminal(48, 8);
        let mut s = Snapshot::default();
        let net = |id: &str| NetworkInfo {
            id: id.into(),
            name: "Ethernet".into(),
            ..Default::default()
        };
        s.networks.state = SampleState::Ready;
        s.networks.data = Some(vec![net("a"), net("b")].into());
        pages.show(&mut term, &PageCtx::read_only(&s));
        pages.handle(PageAction::End, &PageCtx::read_only(&s));
        s.networks.data = Some(vec![net("b"), net("a")].into());
        let ctx = PageCtx::read_only(&s);
        pages.show(&mut term, &ctx);
        assert_eq!(pages.system.target(), Some((Category::Network, Some("b"))));
        pages.handle(PageAction::Related, &ctx);
        assert_eq!(pages.active, crate::core::Domain::Performance);
        assert!(pages.route(super::super::Route::Back));
        pages.show(&mut term, &ctx);
        assert_eq!(pages.system.target(), Some((Category::Network, Some("b"))));
        s.networks.data = Some(vec![net("replacement")].into());
        let ctx = PageCtx::read_only(&s);
        for _ in 0..2 {
            pages.show(&mut term, &ctx);
            assert_eq!(pages.system.target(), None);
            assert!(
                term.backend()
                    .to_string()
                    .contains(tr("system.device_removed"))
            );
            pages.handle(PageAction::Related, &ctx);
            assert_eq!(pages.active, crate::core::Domain::System);
        }
        pages.handle(PageAction::Down, &ctx);
        pages.show(&mut term, &ctx);
        assert_eq!(
            pages.system.target(),
            Some((Category::Network, Some("replacement")))
        );
        s.networks.data = Some(Vec::new().into());
        pages.show(&mut term, &PageCtx::read_only(&s));
        assert_eq!(pages.system.target(), None);
    }

    #[test]
    fn network_and_chart_use_the_selected_adapters_link() {
        use crate::core::{Duplex, LinkSpeed};
        for (lang, full, half, unknown) in [
            ("en-US", "Full duplex", "Half duplex", "Duplex unknown"),
            ("zh-CN", "全双工", "半双工", "双工模式未知"),
        ] {
            crate::i18n::select(lang);
            let mut s = Snapshot::default();
            let net = |id: &str, rx, tx, duplex| NetworkInfo {
                id: id.into(),
                name: "LAN".into(),
                link: Some(LinkSpeed { rx, tx, duplex }),
                ..Default::default()
            };
            s.networks.state = SampleState::Ready;
            s.networks.data = Some(
                vec![
                    net("a", 2_500_000_000, 2_500_000_000, Some(Duplex::Full)),
                    net("b", 100_000_000, 100_000_000, None),
                    net("c", 866_700_000, 433_300_000, Some(Duplex::Half)),
                ]
                .into(),
            );
            let mut pages = Pages::default();
            pages.switch_to(crate::core::Domain::System);
            let mut term = test_terminal(160, 32);
            let ctx = PageCtx::read_only(&s);
            pages.show(&mut term, &ctx);
            let screen = term.backend().to_string();
            let link = format!("LAN · ↓ 866.7 Mbps ↑ 433.3 Mbps · {half}");
            assert!(screen.contains(&format!("LAN · 2.5 Gbps · {full}")));
            assert!(screen.contains(&format!("LAN · 100 Mbps · {unknown}")));
            assert!(screen.contains(&link));
            pages.handle(PageAction::End, &ctx);
            pages.handle(PageAction::Related, &ctx);
            pages.show(&mut term, &ctx);
            assert!(term.backend().to_string().contains(&link));
        }
    }

    #[test]
    fn missing_values_and_uptime_are_localized() {
        for lang in ["zh-CN", "en-US"] {
            crate::i18n::select(lang);
            let mut s = Snapshot::default();
            s.gpus.state = SampleState::Failed(SourceError::Denied);
            s.disks.state = SampleState::Failed(SourceError::Unsupported);
            let values = rows(&s, &mut Expanded::default(), false);
            for text in [
                tr("system.pending"),
                tr("source_errors.denied"),
                tr("source_errors.unsupported"),
            ] {
                assert!(values.iter().any(|r| r.value == text));
            }
            assert_eq!(uptime(90061), format!("1{} 01:01:01", tr("system.days")));
        }
    }

    #[test]
    fn topology_expands_per_socket_and_handles_lost_access() {
        let mut s = Snapshot::default();
        let info = crate::core::MachineInfo {
            os: Ok("Linux".into()),
            kernel: Ok("6.1".into()),
            arch: "x86_64".into(),
            processor: Ok("CPU".into()),
            environment: Ok("KVM"),
            topology: Ok([(0, vec![vec![0, 2]]), (1, vec![vec![1]])].into()),
            physical: Ok(2),
            uptime: Ok(100),
        };
        s.machine.data = Some(info.into());
        let mut pages = Pages::default();
        pages.switch_to(crate::core::Domain::System);
        let mut term = test_terminal(72, 20);
        let ctx = PageCtx::read_only(&s);
        pages.show(&mut term, &ctx);
        let socket = pages
            .system
            .rows
            .iter()
            .position(|r| r.group == Some(Section::Topology))
            .unwrap();
        pages.system.selected = socket;
        assert_eq!(pages.system.rows[socket].value, "▸ 2");
        for _ in 0..2 {
            pages.handle(PageAction::Toggle, &ctx);
            pages.show(&mut term, &ctx);
            assert_eq!(pages.system.rows[socket + 1].value, "0/0 → CPU 0, 2");
            assert_eq!(pages.system.rows[socket + 2].value, "1/0 → CPU 1");
            pages.handle(PageAction::Toggle, &ctx);
            pages.show(&mut term, &ctx);
            assert_eq!(pages.system.rows[socket + 1].label, tr("system.physical"));
        }
        std::sync::Arc::make_mut(s.machine.data.as_mut().unwrap()).topology =
            Err(SourceError::Denied);
        pages.show(&mut term, &PageCtx::read_only(&s));
        assert!(pages.system.rows[socket].group.is_none());
        assert_eq!(pages.system.rows[socket].value, tr("source_errors.denied"));
        assert_eq!(pages.system.rows[socket + 1].value, "2");
    }

    #[test]
    fn auxiliary_mount_toggle_keeps_selection_and_links_to_chart() {
        use crate::core::{DiskInfo, DiskLayout};
        let mut s = Snapshot::default();
        s.disks.state = SampleState::Ready;
        s.disks.data = Some(
            vec![DiskInfo {
                id: "alias".into(),
                name: "/alias".into(),
                layout: DiskLayout {
                    filesystem: "overlay".into(),
                    ..Default::default()
                },
                ..Default::default()
            }]
            .into(),
        );
        let mut pages = Pages::default();
        pages.switch_to(crate::core::Domain::System);
        let ctx = PageCtx::read_only(&s);
        let mut term = test_terminal(64, 20);
        pages.show(&mut term, &ctx);
        let group = pages
            .system
            .rows
            .iter()
            .position(|r| r.group == Some(Section::Storage(Group::Auxiliary)))
            .unwrap();
        assert!(!term.backend().to_string().contains("/alias"));
        pages.system.selected = group;
        assert_eq!(pages.system.target(), None);
        pages.handle(PageAction::Toggle, &ctx);
        pages.show(&mut term, &ctx);
        assert_eq!(pages.system.selected, group);
        let screen = term.backend().to_string();
        assert!(screen.contains("/alias"));
        assert_eq!(screen.matches(tr("system.storage")).count(), 1);
        pages.handle(PageAction::Down, &ctx);
        assert_eq!(pages.system.target(), Some((Category::Disk, Some("alias"))));
        assert!(
            matches!(pages.handle(PageAction::Copy, &ctx), Some(PageIntent::Copy(value)) if value.starts_with("/alias · "))
        );
        pages.handle(PageAction::Related, &ctx);
        assert_eq!(pages.active, crate::core::Domain::Performance);
        pages.route(super::super::Route::Back);
        pages.show(&mut term, &ctx);
        assert_eq!(pages.system.target(), Some((Category::Disk, Some("alias"))));
        let click = crate::ui::testing::mouse(
            crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
            5,
            group as u16 + 1,
        );
        assert!(pages.mouse(click));
        pages.show(&mut term, &ctx);
        assert!(!term.backend().to_string().contains("/alias"));
    }
}
