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
    scroll: ScrollArea,
    rows: Vec<Row>,
    selected: usize,
    offset: usize,
    height: usize,
}

struct Row {
    label: &'static str,
    value: String,
    category: Option<Category>,
    id: Option<String>,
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

fn rows(s: &Snapshot) -> Vec<Row> {
    use Category::*;
    let mut rows = vec![];
    let mut add = |label, value, category, id: Option<&str>| {
        rows.push(Row {
            label,
            value,
            category,
            id: id.map(str::to_owned),
        })
    };
    let machine = s.machine.data.as_deref();
    let pending = || missing(s.machine.state);
    add(
        tr("system.os"),
        machine.map_or_else(pending, |m| field(&m.os)),
        None,
        None,
    );
    add(
        tr("system.kernel"),
        machine.map_or_else(pending, |m| format!("{} · {}", field(&m.kernel), m.arch)),
        None,
        None,
    );
    let elapsed = s
        .machine
        .sampled_instant
        .map_or(0, |t| t.elapsed().as_secs());
    add(
        tr("system.uptime"),
        machine.map_or_else(pending, |m| {
            m.uptime
                .map_or_else(|e| e.to_string(), |n| uptime(n.saturating_add(elapsed)))
        }),
        None,
        None,
    );
    add(
        "CPU",
        machine.map_or_else(pending, |m| field(&m.processor)),
        Some(Cpu),
        None,
    );
    let system = s.system.data.as_deref();
    add(
        tr("system.physical"),
        machine.map_or_else(pending, |m| field(&m.physical)),
        Some(Cpu),
        None,
    );
    add(
        tr("system.logical"),
        system.map_or_else(|| missing(s.system.state), |v| v.cores.len().to_string()),
        Some(Cpu),
        None,
    );
    add(
        tr("performance.memory.label"),
        system.map_or_else(|| missing(s.system.state), |v| bytes(v.memory_total)),
        Some(Memory),
        None,
    );
    let gpus = s.gpus.data.as_deref().map_or(&[][..], Vec::as_slice);
    if gpus.is_empty() || s.gpus.state != SampleState::Ready {
        add("GPU", missing(s.gpus.state), Some(Gpu), None);
    }
    for gpu in gpus {
        let memory = gpu.memory_total.map_or_else(|| "—".into(), bytes);
        add(
            "GPU",
            format!("{} · {memory}", gpu.name),
            Some(Gpu),
            Some(&gpu.id),
        );
    }
    let disks = s.disks.data.as_deref().map_or(&[][..], Vec::as_slice);
    let storage = tr("system.storage");
    if disks.is_empty() || s.disks.state != SampleState::Ready {
        add(storage, missing(s.disks.state), Some(Disk), None);
    }
    let tree = super::performance::DiskTree::new(disks);
    let mut append = |disk: &crate::core::DiskInfo, prefix: &str| {
        let mut value = format!("{prefix}{} · {}", disk.name, bytes(disk.total));
        if !disk.layout.filesystem.is_empty() {
            value.push_str(" · ");
            value.push_str(&disk.layout.filesystem);
        }
        add(storage, value, Some(Disk), Some(&disk.id));
    };
    for disk in &tree.roots {
        append(disk, "");
        tree.descendants(disk, |child, guide, last| {
            let branch = if last { "└─" } else { "├─" };
            append(child, &format!("{guide}{branch} "));
        });
    }
    let nets = s.networks.data.as_deref().map_or(&[][..], Vec::as_slice);
    let network = tr("performance.network.label");
    if nets.is_empty() || s.networks.state != SampleState::Ready {
        add(network, missing(s.networks.state), Some(Network), None);
    }
    for net in nets {
        add(network, net.name.clone(), Some(Network), Some(&net.id));
    }
    rows
}

impl SystemPage {
    pub(super) fn target(&self) -> Option<(Category, Option<&str>)> {
        let row = self.rows.get(self.selected)?;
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
        true
    }
    fn handle(&mut self, action: PageAction, _: &PageCtx<'_>) -> Option<PageIntent> {
        if let Some(i) =
            selection::navigate(action, self.selected, true, self.rows.len(), self.height)
        {
            self.selected = i;
        }
        None
    }
    fn draw(&mut self, frame: &mut Frame<'_>, ctx: &PageCtx<'_>) {
        let area = frame.area();
        if !layout::fits(area, Tab::System) {
            frame.render_widget(tr("app.terminal_too_small"), area);
            return;
        }
        let warning = status_bar::health(&ctx.snapshot.system);
        let [title, body, status, keys] = layout::page_regions(
            area,
            ctx.message.is_some() || warning.is_some(),
            ctx.sidebar_collapsed,
        );
        tabs::draw_underlined_title(frame, title, Tab::System, ctx, String::new());
        let next = rows(ctx.snapshot);
        if let Some((category, Some(id))) = self.target() {
            self.selected = next
                .iter()
                .position(|r| r.category == Some(category) && r.id.as_deref() == Some(id))
                .or_else(|| next.iter().position(|r| r.category == Some(category)))
                .unwrap_or_default();
        }
        self.selected = self.selected.min(next.len() - 1);
        self.rows = next;
        self.height = body.height.into();
        self.offset = selection::offset(self.offset, self.selected, self.rows.len(), self.height);
        let colors = palette();
        let width = (body.width / 3).clamp(8, 17);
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
            let mut line = Line::from(vec![marker.into(), row.label.fg(colors.accent).bold()]);
            let padding = usize::from(width).saturating_sub(line.width());
            line.push_span(" ".repeat(padding));
            line.push_span(clean_name(&row.value));
            if selected {
                line = line.bg(colors.selection);
            }
            frame.render_widget(line, Rect::new(body.x, y, body.width.saturating_sub(1), 1));
        }
        self.scroll.draw(frame, body, self.rows.len(), self.offset);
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
                (
                    Binding::ShowChart,
                    if self.rows[self.selected].category.is_some() {
                        tr("system.chart")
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
    fn device_identity_survives_reorder_jump_and_back() {
        let mut pages = Pages::default();
        pages.switch_to(Tab::System);
        let mut term = test_terminal(48, 8);
        let mut s = Snapshot::default();
        let net = |id: &str| NetworkInfo {
            id: id.into(),
            name: id.into(),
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
        assert_eq!(pages.active, Tab::Performance);
        assert!(pages.route(super::super::Route::Back));
        pages.show(&mut term, &ctx);
        assert_eq!(pages.system.target(), Some((Category::Network, Some("b"))));
        s.networks.data = Some(Vec::new().into());
        pages.show(&mut term, &PageCtx::read_only(&s));
        assert_eq!(pages.system.target(), Some((Category::Network, None)));
    }

    #[test]
    fn missing_values_and_uptime_are_localized() {
        for lang in ["zh-CN", "en-US"] {
            crate::i18n::select(lang);
            let mut s = Snapshot::default();
            s.gpus.state = SampleState::Failed(SourceError::Denied);
            s.disks.state = SampleState::Failed(SourceError::Unsupported);
            let values = rows(&s);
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
}
