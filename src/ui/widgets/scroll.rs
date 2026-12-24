//! Geometry from the last rendered frame, including only actual list rows.
use crate::ui::theme::palette;
use crossterm::event::{MouseButton::Left, MouseEvent, MouseEventKind::*};
use ratatui::{Frame, layout::Rect, style::Stylize};

#[derive(Default)]
pub struct ScrollArea {
    area: Rect,
    len: usize,
    offset: usize,
    grabbed: Option<usize>,
}

pub struct Hit {
    pub index: usize,
    pub offset: usize,
    pub clicked: bool,
}

impl ScrollArea {
    // A table has a fixed header. Reserve the last column only for overflow.
    pub fn table(mut table: Rect, len: usize) -> Rect {
        if len > usize::from(table.height.saturating_sub(1)) {
            table.width = table.width.saturating_sub(1);
        }
        table
    }

    pub fn draw_table(
        &mut self,
        frame: &mut Frame<'_>,
        mut table: Rect,
        len: usize,
        offset: usize,
    ) {
        table.y += 1;
        table.height = table.height.saturating_sub(1);
        self.draw(frame, table, len, offset);
    }

    pub fn draw(&mut self, frame: &mut Frame<'_>, area: Rect, len: usize, offset: usize) {
        if self.area != area || len != self.len {
            self.grabbed = None;
        }
        self.area = area;
        self.len = len;
        self.offset = offset;
        if area.is_empty() || len <= usize::from(area.height) {
            return;
        }
        let (start, size) = self.thumb();
        for i in 0..area.height {
            let cell = if (start..start + size).contains(&usize::from(i)) {
                "█".fg(palette().accent)
            } else {
                "│".fg(palette().secondary)
            };
            frame.render_widget(cell, Rect::new(area.right() - 1, area.y + i, 1, 1));
        }
    }

    fn thumb(&self) -> (usize, usize) {
        let h = usize::from(self.area.height);
        let size = (h * h / self.len).max(1);
        let max = self.len - h;
        ((self.offset.min(max) * (h - size) + max / 2) / max, size)
    }

    pub fn row_at(&self, x: u16, y: u16) -> Option<Rect> {
        self.row_where(x, y, |_| true)
    }

    pub fn row_where(
        &self,
        x: u16,
        y: u16,
        selectable: impl FnOnce(usize) -> bool,
    ) -> Option<Rect> {
        if !self.area.contains((x, y).into()) {
            return None;
        }
        let overflow = self.len > usize::from(self.area.height);
        if overflow && x == self.area.right() - 1 {
            return Some(Rect::new(x, self.area.y, 1, self.area.height));
        }
        let index = self.offset + usize::from(y - self.area.y);
        (index < self.len && selectable(index)).then_some(Rect::new(
            self.area.x,
            y,
            self.area.width - u16::from(overflow),
            1,
        ))
    }

    pub fn hit(&mut self, event: MouseEvent, current: usize) -> Option<Hit> {
        let area = self.area;
        let h = usize::from(area.height);
        if !matches!(event.kind, Drag(Left)) {
            self.grabbed = None;
        }
        if area.is_empty() || self.len == 0 {
            return None;
        }
        let y = usize::from(event.row.saturating_sub(area.y));
        let max = self.len.saturating_sub(h);
        let offset = match event.kind {
            Drag(Left) => {
                let grab = self.grabbed?;
                let travel = h - self.thumb().1;
                if travel == 0 {
                    return None;
                }
                (y.saturating_sub(grab).min(travel) * max + travel / 2) / travel
            }
            _ if !area.contains((event.column, event.row).into()) => return None,
            Down(Left) if max > 0 && event.column == area.right() - 1 => {
                let (start, size) = self.thumb();
                if (start..start + size).contains(&y) {
                    self.grabbed = Some(y - start);
                    return None;
                }
                let travel = h - size;
                // A one-cell track is entirely covered by its thumb.
                if travel == 0 {
                    return None;
                }
                let target = y.saturating_sub(size / 2).min(travel);
                self.grabbed = Some(y - target);
                (target * max + travel / 2) / travel
            }
            Down(Left) => {
                let index = self.offset + y;
                return (index < self.len).then_some(Hit {
                    index,
                    offset: self.offset,
                    clicked: true,
                });
            }
            ScrollUp | ScrollDown => {
                let delta: isize = if event.kind == ScrollUp { -3 } else { 3 };
                if max == 0 {
                    let index = current
                        .saturating_add_signed(delta.signum())
                        .min(self.len - 1);
                    return (index != current).then_some(Hit {
                        index,
                        offset: 0,
                        clicked: false,
                    });
                }
                self.offset.saturating_add_signed(delta).min(max)
            }
            _ => return None,
        };
        if offset == self.offset {
            return None;
        }
        Some(Hit {
            index: current.clamp(offset, offset + h - 1),
            offset,
            clicked: false,
        })
    }
}
