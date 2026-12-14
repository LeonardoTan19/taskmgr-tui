use super::*;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers as Mods};

fn install(text: &str) -> Vec<&'static str> {
    let mut invalid = vec![];
    let config = text.parse::<toml::Table>().unwrap();
    Keys::parse(Some(&Value::Table(config)), &mut invalid).install();
    invalid
}
fn lookup(name: &str, focus: Focus) -> Option<Binding> {
    resolve(Chord::parse(name).unwrap(), focus)
}

#[test]
fn every_default_alias_resolves_in_its_own_context() {
    let config = include_str!("../default.toml")
        .parse::<toml::Table>()
        .unwrap();
    let count: usize = config["keybindings"]
        .as_table()
        .unwrap()
        .values()
        .map(|v| v.as_table().unwrap().len())
        .sum();
    assert_eq!(count, REGISTRY.len());
    for &(binding, path, mask) in REGISTRY {
        for focus in [
            Focus::Processes,
            Focus::Header,
            Focus::Performance,
            Focus::Services,
            Focus::Startup,
            Focus::Sessions,
        ] {
            if focus as u8 & mask == 0 {
                continue;
            }
            for key in &DEFAULTS.0[&binding] {
                assert_eq!(resolve(*key, focus), Some(binding), "{path} {focus:?}");
            }
        }
    }
}

#[test]
fn swaps_aliases_and_disjoint_scopes() {
    use Binding::*;
    let invalid = install(
        r#"
        [global]
        quit="r"
        refresh=["q","F6"]
        [processes]
        sort="x"
        [performance]
        toggle="f"
        [startup]
        toggle="Enter"
        [services]
        toggle="Enter"
    "#,
    );
    assert!(invalid.is_empty(), "{invalid:?}");
    for (key, focus, id) in [
        ("r", Focus::Sessions, Quit),
        ("q", Focus::Header, Refresh),
        ("F6", Focus::Services, Refresh),
        ("x", Focus::Processes, Kill),
        ("x", Focus::Header, Sort),
        ("f", Focus::Performance, Toggle),
        ("f", Focus::Startup, Filter),
        ("Enter", Focus::Startup, Startup),
        ("Enter", Focus::Services, Service),
        ("Enter", Focus::Processes, Detail),
    ] {
        assert_eq!(lookup(key, focus), Some(id))
    }
    assert_eq!(lookup("F5", Focus::Sessions), None);
    assert_eq!(lookup("Space", Focus::Startup), None);
    assert_eq!(lookup("Enter", Focus::Sessions), None);
}

#[test]
fn conflicting_overrides_fall_back_until_unambiguous() {
    let invalid = install(
        r#"
        [global]
        quit="z"
        refresh=["F7","z"]
        reload="q"
        language="Ctrl+C"
        [list]
        up=[]
        down=["Down",1]
        filter="/"
        [services]
        toggle="Up"
    "#,
    );
    for field in [
        "global.quit",
        "global.refresh",
        "global.reload",
        "global.language",
        "list.up",
        "list.down",
        "services.toggle",
    ] {
        assert!(invalid.contains(&field), "{field} {invalid:?}");
    }
    assert_eq!(lookup("q", Focus::Services), Some(Binding::Quit));
    assert_eq!(lookup("R", Focus::Services), Some(Binding::Reload));
    assert_eq!(lookup("Up", Focus::Services), Some(Binding::Up));
    assert_eq!(lookup("/", Focus::Services), Some(Binding::Filter));
    assert_eq!(lookup("F7", Focus::Services), None);
}

#[test]
fn legacy_aliases_and_group_precedence() {
    assert!(install("refresh='v'\nkill='b'\nup='u'\nfilter='g'\n[list]\nfilter='/'").is_empty());
    for key in ["v", "F5"] {
        assert_eq!(lookup(key, Focus::Processes), Some(Binding::Refresh))
    }
    for key in ["b", "Delete"] {
        assert_eq!(lookup(key, Focus::Processes), Some(Binding::Kill))
    }
    for key in ["u", "Up"] {
        assert_eq!(lookup(key, Focus::Processes), Some(Binding::Up))
    }
    assert_eq!(lookup("g", Focus::Processes), None);
    assert_eq!(Binding::Filter.label(), "/");
    assert!(install("").is_empty());
    assert_eq!(Binding::Filter.label(), "f");
}

#[test]
fn normalizes_terminal_variants_and_rejects_malformed_keys() {
    use KeyCode::*;
    for (text, code, mods) in [
        ("Shift+Tab", BackTab, Mods::NONE),
        ("BackTab", Tab, Mods::SHIFT),
        ("Shift+x", Char('X'), Mods::NONE),
        ("X", Char('x'), Mods::SHIFT),
        ("Ctrl+F", Char('f'), Mods::CONTROL),
        ("Alt+Shift+F2", F(2), Mods::ALT | Mods::SHIFT),
        ("Shift+Space", Char(' '), Mods::SHIFT),
        ("Ctrl++", Char('+'), Mods::CONTROL),
    ] {
        assert_eq!(
            Chord::parse(text),
            Some(Chord::event(KeyEvent::new(code, mods))),
            "{text}"
        );
    }
    for bad in [
        "",
        "Ctrl+",
        "Ctrl+C",
        "ctrl+shift+c",
        "Alt+Alt+x",
        "F25",
        "F0",
        "xy",
        "Shift+1",
        "Foo+Up",
    ] {
        assert!(Chord::parse(bad).is_none(), "{bad}");
    }
}
