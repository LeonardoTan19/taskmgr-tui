//! Render the terminal cell grid, independent of the host terminal palette.
use ratatui::{
    buffer::Buffer,
    style::{Color, Modifier},
    text::Span,
};
use std::fmt::Write;

const W: usize = 10;
const H: usize = 24;

fn rgb(color: Color, default: u32) -> u32 {
    use Color::*;
    // ANSI 0..15 use the Windows Terminal Campbell colors.
    const ANSI: [u32; 16] = [
        0x0c0c0c, 0xc50f1f, 0x13a10e, 0xc19c00, 0x0037da, 0x881798, 0x3a96dd, 0xcccccc, 0x767676,
        0xe74856, 0x16c60c, 0xf9f1a5, 0x3b78ff, 0xb4009e, 0x61d6d6, 0xf2f2f2,
    ];
    match color {
        Reset => default,
        Rgb(r, g, b) => u32::from_be_bytes([0, r, g, b]),
        Indexed(i @ 0..=15) => ANSI[i as usize],
        Indexed(i @ 16..=231) => {
            let n = i - 16;
            let step = |k: u8| if k == 0 { 0 } else { 55 + 40 * k };
            u32::from_be_bytes([0, step(n / 36), step(n / 6 % 6), step(n % 6)])
        }
        Indexed(i) => u32::from(8 + (i - 232) * 10) * 0x010101,
        named => {
            let colors = [
                Black,
                Red,
                Green,
                Yellow,
                Blue,
                Magenta,
                Cyan,
                Gray,
                DarkGray,
                LightRed,
                LightGreen,
                LightYellow,
                LightBlue,
                LightMagenta,
                LightCyan,
                White,
            ];
            ANSI[colors.iter().position(|c| *c == named).unwrap()]
        }
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn rect(out: &mut String, x: usize, y: usize, w: usize, h: usize, color: u32) {
    writeln!(
        out,
        r##"<rect x="{x}" y="{y}" width="{w}" height="{h}" fill="#{color:06x}"/>"##
    )
    .unwrap();
}

pub fn encode(buf: &Buffer, title: &str) -> String {
    let width = usize::from(buf.area.width) * W;
    let height = usize::from(buf.area.height) * H;
    let mut out = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}" font-family="JetBrains Mono, Consolas, WenQuanYi Zen Hei, Microsoft YaHei, monospace" font-size="16" text-anchor="middle">
<title>{}</title>
"#,
        escape(title)
    );
    let mut ink = String::new();
    for (row, cells) in buf.content.chunks(buf.area.width.into()).enumerate() {
        let y = row * H;
        let mut col = 0;
        let mut start = 0;
        let mut background = None;
        while col < cells.len() {
            let cell = &cells[col];
            let glyph = cell.symbol();
            let x = col * W;
            // Ratatui resets the continuation cell after a wide grapheme.
            let columns = Span::raw(glyph).width().max(1);
            col += columns;
            let mut fg = rgb(cell.fg, 0xcccccc);
            let mut bg = rgb(cell.bg, 0x0c0c0c);
            let has = |flag| cell.modifier.contains(flag);
            if has(Modifier::REVERSED) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if background != Some(bg) {
                if let Some(last) = background {
                    rect(&mut out, start, y, x - start, H, last);
                }
                start = x;
                background = Some(bg);
            }
            if has(Modifier::HIDDEN) {
                continue;
            }
            if has(Modifier::UNDERLINED) {
                // SGR 58 overrides the foreground color for the underline only.
                let color = rgb(cell.underline_color, fg);
                rect(&mut ink, x, y + H - 2, columns * W, 1, color);
            }
            if glyph.trim().is_empty() || fg == bg {
                continue;
            }
            match glyph {
                "┼" => {
                    rect(&mut ink, x, y + H / 2, W, 1, fg);
                    rect(&mut ink, x + W / 2, y, 1, H, fg);
                }
                "─" => rect(&mut ink, x, y + H / 2, W, 1, fg),
                "│" => rect(&mut ink, x + W / 2, y, 1, H, fg),
                "▎" => rect(&mut ink, x, y, 3, H, fg),
                "▁" | "▂" | "▃" | "▄" | "▅" | "▆" | "▇" | "█" => {
                    let h = (glyph.chars().next().unwrap() as usize - 0x2580) * H / 8;
                    rect(&mut ink, x, y + H - h, W, h, fg);
                }
                // Braille fonts vary widely. Preserve the exact two-by-four dot mask.
                _ if ('⠁'..='⣿').contains(&glyph.chars().next().unwrap()) => {
                    let mask = glyph.chars().next().unwrap() as u32 - 0x2800;
                    for (bit, (dx, dy)) in [
                        (2, 3),
                        (2, 9),
                        (2, 15),
                        (7, 3),
                        (7, 9),
                        (7, 15),
                        (2, 21),
                        (7, 21),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        if mask & (1 << bit) != 0 {
                            writeln!(
                                ink,
                                r##"<circle cx="{}" cy="{}" r="1.7" fill="#{fg:06x}"/>"##,
                                x + dx,
                                y + dy
                            )
                            .unwrap();
                        }
                    }
                }
                _ => {
                    let bold = if has(Modifier::BOLD) {
                        r#" font-weight="bold""#
                    } else {
                        ""
                    };
                    let dim = if has(Modifier::DIM) {
                        r#" opacity="0.65""#
                    } else {
                        ""
                    };
                    writeln!(
                        ink,
                        r##"<text x="{}" y="{}" fill="#{fg:06x}"{bold}{dim}>{}</text>"##,
                        x + columns * W / 2,
                        y + 18,
                        escape(glyph)
                    )
                    .unwrap();
                }
            }
        }
        rect(&mut out, start, y, width - start, H, background.unwrap());
    }
    out.push_str(&ink);
    out.push_str("</svg>\n");
    out
}
