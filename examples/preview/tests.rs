use super::*;
use ratatui::{buffer::Buffer, layout::Rect, style::Color};

#[test]
fn validates_inputs_before_rendering() {
    for (key, value) in [
        ("--size", "0x24"),
        ("--size", "99999x20"),
        ("--size", "80x"),
        ("--size", "80x24,1x1"),
        ("--lang", "auto"),
        ("--theme", "../default"),
        ("--page", "missing"),
    ] {
        assert!(Options::try_parse_from(["preview", key, value]).is_err());
    }
}

#[test]
fn wide_glyphs_keep_their_background_and_svg_is_escaped() {
    let mut buf = Buffer::empty(Rect::new(0, 0, 6, 1));
    buf.set_string(0, 0, "中<&⡀>", Color::Indexed(196));
    buf[(0, 0)].set_bg(Color::Rgb(10, 20, 30));
    let svg = svg::encode(&buf, "A&B");
    assert!(svg.contains("A&amp;B"));
    assert!(svg.contains("width=\"20\" height=\"24\" fill=\"#0a141e\""));
    assert!(svg.contains("x=\"10\" y=\"18\" fill=\"#ff0000\">中"));
    assert!(svg.contains("&lt;") && svg.contains("&amp;") && svg.contains("&gt;"));
    assert!(svg.contains("cx=\"42\" cy=\"21\""));
}

#[test]
fn underlines_use_their_own_color_and_fall_back_to_foreground() {
    use ratatui::style::{Modifier, Style};
    let mut buf = Buffer::empty(Rect::new(0, 0, 2, 1));
    let underlined = Style::new()
        .fg(Color::Rgb(255, 0, 0))
        .add_modifier(Modifier::UNDERLINED);
    buf.set_string(0, 0, "ab", underlined);
    buf[(1, 0)].underline_color = Color::Rgb(0, 0, 255);
    let svg = svg::encode(&buf, "underline");
    assert!(svg.contains(r##"<rect x="0" y="22" width="10" height="1" fill="#ff0000"/>"##));
    assert!(svg.contains(r##"<rect x="10" y="22" width="10" height="1" fill="#0000ff"/>"##));
}

#[test]
fn check_compares_the_full_matrix_without_overwriting() {
    let mut opts = Options::parse_from([
        "preview",
        "--lang",
        "en-US,zh-CN",
        "--size",
        "79x17,112x26",
        "--theme",
        "default,violet",
        "--page",
        "processes,performance",
        "--readonly",
        "--collapsed",
        "--no-heatmap",
    ]);
    opts.out = std::env::temp_dir().join(format!(
        "taskmgr-preview-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    opts.check = true;
    assert!(run(&opts).is_err());
    assert!(!opts.out.exists());
    opts.check = false;
    fs::create_dir(&opts.out).unwrap();
    run(&opts).unwrap();
    assert_eq!(fs::read_dir(&opts.out).unwrap().count(), 16);
    opts.check = true;
    run(&opts).unwrap();
    let path = opts
        .out
        .join("processes.en-US.violet.79x17.collapsed.readonly.no-heatmap.svg");
    fs::write(&path, b"baseline").unwrap();
    assert!(run(&opts).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"baseline");
    fs::remove_dir_all(&opts.out).unwrap();
}
