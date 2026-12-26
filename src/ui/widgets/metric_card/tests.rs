use super::*;
use crate::ui::testing::test_terminal;
use crate::ui::theme::palette;

#[test]
fn bars_follow_the_smaller_series_at_each_sample() {
    let now = Instant::now();
    let window = Window {
        origin: now,
        now,
        span: Duration::from_secs(3),
    };
    let t = |age| now - Duration::from_secs(age);
    let series = [
        Series {
            name: "读取",
            color: palette().accent,
            values: vec![(t(3), 23.), (t(2), 100.), (t(1), 50.)],
        },
        Series {
            name: "写入",
            color: Color::LightMagenta,
            values: vec![(t(3), 100.), (t(2), 23.), (t(1), 50.), (now, 50.)],
        },
    ];
    let mut terminal = test_terminal(4, 10);
    terminal
        .draw(|frame| {
            draw_bars(frame, frame.area(), &series, window, 100., true);
        })
        .unwrap();
    let buf = terminal.backend().buffer();
    for (x, low, high) in [
        (0, palette().accent, Color::LightMagenta),
        (1, Color::LightMagenta, palette().accent),
    ] {
        for y in 0..10 {
            if y == 7 || y == 0 {
                assert_eq!(buf[(x, y)].fg, if y == 7 { low } else { high });
            }
            assert_eq!(buf[(x, y)].symbol(), "⣿");
        }
    }
    assert_eq!(buf[(2, 5)].fg, palette().accent);
    assert_eq!(buf[(3, 9)].fg, Color::LightMagenta);
    assert_eq!(buf[(3, 4)].symbol(), " ");

    let metric = Metric {
        detail: "磁盘".into(),
        readings: Default::default(),
        status: None,
        series: series.into(),
        unit: Unit::Rate,
    };
    let mut terminal = test_terminal(40, 15);
    terminal
        .draw(|frame| {
            draw_metric(frame, frame.area(), &metric, window);
        })
        .unwrap();
    let buf = terminal.backend().buffer();
    for (label, color) in [("读", palette().accent), ("写", Color::LightMagenta)] {
        assert_eq!(
            buf.content
                .iter()
                .find(|cell| cell.symbol() == label)
                .unwrap()
                .fg,
            color
        );
    }
}

#[test]
fn chart_clock_preserves_gaps_and_does_not_restart_on_input() {
    let origin = Instant::now();
    let at = |ms| origin + Duration::from_millis(ms);
    let series = [Series {
        name: "CPU",
        color: palette().accent,
        values: vec![(at(2000), 20.), (at(500), 10.), (origin, 100.)],
    }];
    let render_at = |ms, width| {
        let window = Window {
            origin,
            now: at(ms),
            span: Duration::from_secs(4),
        };
        let mut terminal = test_terminal(width, 2);
        let mut next = None;
        terminal
            .draw(|frame| {
                next = draw_bars(frame, frame.area(), &series, window, 100., true);
            })
            .unwrap();
        let buf = terminal.backend().buffer();
        let heights: Vec<_> = (0..width)
            .map(|x| (0..2).filter(|&y| buf[(x, y)].symbol() != " ").count())
            .collect();
        (heights, next)
    };
    let first = render_at(2000, 5);
    assert_eq!(first, (vec![0, 0, 2, 0, 1], Some(at(3000))));
    assert_eq!(render_at(2999, 5), first);
    assert_eq!(render_at(3000, 5), (vec![0, 2, 0, 1, 0], Some(at(4000))));
    assert_eq!(render_at(3000, 9).1, Some(at(3500)));
    assert_eq!(render_at(4001, 5).0, vec![1, 0, 1, 0, 0]);
    assert_eq!(render_at(6001, 5), (vec![0; 5], None));
}

#[test]
fn dense_column_shows_both_extrema_in_either_sample_order() {
    let now = Instant::now();
    let window = Window {
        origin: now,
        now,
        span: Duration::from_secs(4),
    };
    for (a, b) in [(100., 25.), (25., 100.)] {
        let series = [Series {
            name: "CPU",
            color: palette().accent,
            values: vec![
                (now - Duration::from_millis(100), a),
                (now - Duration::from_millis(300), 50.),
                (now - Duration::from_millis(500), b),
            ],
        }];
        let mut term = test_terminal(5, 4);
        term.draw(|f| {
            draw_bars(f, f.area(), &series, window, 100., true);
        })
        .unwrap();
        let buf = term.backend().buffer();
        assert_eq!(buf[(3, 3)].symbol(), "⣿");
        for y in 0..3 {
            assert_eq!(buf[(3, y)].symbol(), "⢸");
        }
    }
}

#[test]
fn network_chart_has_left_scale_and_solid_bars_without_grid() {
    let now = Instant::now();
    let window = Window {
        origin: now,
        now,
        span: Duration::from_secs(60),
    };
    let metric = Metric {
        detail: "Network".into(),
        readings: Default::default(),
        status: None,
        unit: Unit::NetworkRate,
        series: vec![Series {
            name: "Rx",
            color: palette().accent,
            values: vec![(now, 100.)],
        }],
    };
    let mut terminal = test_terminal(48, 10);
    terminal
        .draw(|f| {
            draw_metric(f, f.area(), &metric, window);
        })
        .unwrap();
    let buf = terminal.backend().buffer();
    assert_eq!(buf[(0, 8)].symbol(), "0");
    for y in 3..=8 {
        assert_eq!(buf[(24, y)].symbol(), " ");
        assert_eq!(buf[(47, y)].symbol(), "⣿");
        assert_eq!(buf[(47, y)].fg, palette().accent);
        assert_eq!(buf[(47, y)].bg, Color::Reset);
    }
}
