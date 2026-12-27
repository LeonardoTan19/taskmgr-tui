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
    // Expected scopes must not depend on the registry masks used by resolve().
    use Binding::*;
    let focuses = [
        Focus::Processes,
        Focus::Inspector,
        Focus::Header,
        Focus::Performance,
        Focus::Services,
        Focus::Startup,
        Focus::Sessions,
        Focus::Network,
        Focus::System,
        Focus::Settings,
        Focus::SettingsOption,
    ];
    for &(binding, path, _) in REGISTRY {
        let (group, name) = path.split_once('.').unwrap();
        let value = &config["keybindings"][group][name];
        let aliases = value
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_else(|| std::slice::from_ref(value));
        assert!(!aliases.is_empty(), "{path}");
        for focus in focuses {
            let active = match binding {
                Help | Quit | Refresh | Reload | Settings | Record | NextTab | PrevTab => true,
                HistoryBack | HistoryForward => {
                    !matches!(focus, Focus::Settings | Focus::SettingsOption)
                }
                Down | Home | End => focus != Focus::SettingsOption,
                Up => !matches!(focus, Focus::Header | Focus::SettingsOption),
                PageUp | PageDown => !matches!(
                    focus,
                    Focus::Header | Focus::Settings | Focus::SettingsOption
                ),
                PrevCategory | NextCategory | EditSetting | BackSetting | AddShortcut
                | ResetShortcut => focus == Focus::Settings,
                PrevOption | NextOption => focus == Focus::SettingsOption,
                Filter if focus == Focus::Inspector => false,
                Filter | Clear => !matches!(
                    focus,
                    Focus::Performance | Focus::System | Focus::Settings | Focus::SettingsOption
                ),
                Header => matches!(
                    focus,
                    Focus::Processes
                        | Focus::Header
                        | Focus::Startup
                        | Focus::Services
                        | Focus::Sessions
                        | Focus::Network
                ),
                ToggleSystem => matches!(focus, Focus::Performance | Focus::System),
                SystemCopy | SystemToggle | ShowChart => focus == Focus::System,
                ShowOwner => focus == Focus::Network,
                RecordProcess => matches!(focus, Focus::Processes | Focus::Inspector),
                Reveal | CopyField | SectionPrevious | SectionNext => focus == Focus::Inspector,
                ShowNetwork | Inspect | Tree | Descendants | Kill | KillTree | Fold | FoldAll => {
                    focus == Focus::Processes
                }
                ColumnLeft | ColumnRight | Sort => focus == Focus::Header,
                Left | Right | Toggle | CpuGrid => focus == Focus::Performance,
                Service => focus == Focus::Services,
                StartupDetail | Startup => focus == Focus::Startup,
            };
            for alias in aliases {
                let key = alias.as_str().unwrap();
                assert_eq!(
                    lookup(key, focus) == Some(binding),
                    active,
                    "{path} {key} {focus:?}"
                );
            }
        }
    }
    // The header must leave both chords unbound, even to unrelated actions.
    assert_eq!(lookup("Ctrl+Up", Focus::Header), None);
    assert_eq!(lookup("Ctrl+Down", Focus::Header), None);
}

#[test]
fn swaps_aliases_and_disjoint_scopes() {
    use Binding::*;
    let invalid = install(
        r#"
        [global]
        quit="r"
        refresh=["q","F6"]
        [header]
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
        ("Enter", Focus::Processes, Inspect),
    ] {
        assert_eq!(lookup(key, focus), Some(id))
    }
    assert_eq!(lookup("F5", Focus::Sessions), None);
    assert_eq!(lookup("Space", Focus::Startup), None);
    assert_eq!(lookup("Enter", Focus::Sessions), None);
    assert!(install("[list]\nfilter='/'").is_empty());
    assert_eq!(Binding::Filter.label(), "/");
    assert!(install("").is_empty());
    assert_eq!(Binding::Filter.label(), "f");
}

#[test]
fn conflicting_overrides_fall_back_until_unambiguous() {
    let invalid = install(
        r#"
        [global]
        quit="z"
        refresh=["F7","z"]
        reload="q"
        settings="Ctrl+C"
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
        "global.settings",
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
    install("");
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

#[test]
fn settings_bindings_and_options_enforce_conflicts_and_reserved_keys() {
    for candidate in ["Up", "Tab", "Delete"] {
        let invalid = install(&format!("[settings]\nadd = '{candidate}'"));
        assert!(invalid.contains(&"settings.add"), "{candidate}");
    }
    assert!(install("[settings]\nadd = ['F7','x']\nreset = 'F8'").is_empty());
    assert_eq!(lookup("x", Focus::Settings), Some(Binding::AddShortcut));
    assert_eq!(lookup("x", Focus::Processes), Some(Binding::Kill));
    assert_eq!(lookup("F8", Focus::Settings), Some(Binding::ResetShortcut));
    let keys = Keys::parse(None, &mut vec![]);
    let owner = |key| keys.conflict("settings", "next_option", Chord::parse(key).unwrap());
    assert_eq!(owner("Right"), None);
    assert_eq!(owner("Left"), Some("settings.prev_option"));
    assert_eq!(owner("q"), Some("global.quit"));
    for key in ["Enter", "Esc"] {
        assert_eq!(
            install(&format!("[settings]\nnext_option='{key}'")),
            ["settings.next_option"]
        );
    }
    install("");
}

#[test]
fn registry_matches_defaults_without_focus_conflicts() {
    use std::collections::BTreeSet;
    let config = include_str!("../default.toml")
        .parse::<toml::Table>()
        .unwrap();
    let mut paths = BTreeSet::new();
    for (group, fields) in config["keybindings"].as_table().unwrap() {
        for key in fields.as_table().unwrap().keys() {
            paths.insert(format!("{group}.{key}"));
        }
    }
    for (i, &(id, path, mask)) in REGISTRY.iter().enumerate() {
        assert!(
            paths.remove(path),
            "missing default or repeated registration: {path}"
        );
        for &(other, other_path, other_mask) in &REGISTRY[..i] {
            if mask & other_mask != 0 {
                for key in &DEFAULTS.0[&id] {
                    assert!(
                        !DEFAULTS.0[&other].contains(key),
                        "{path} conflicts with {other_path}: {key:?}"
                    );
                }
            }
        }
    }
    assert!(paths.is_empty(), "unregistered shortcuts: {paths:?}");
}

#[test]
fn removed_bindings_are_unknown_and_do_not_override_other_shortcuts() {
    let invalid = install(
        r#"
        [global]
        language = "F6"
        [processes]
        detail = "F7"
        inspect = "i"
        tree = "F8"
    "#,
    );
    assert!(invalid.contains(&"keybindings"));
    assert_eq!(lookup("L", Focus::Processes), None);
    assert_eq!(lookup("F6", Focus::Processes), None);
    assert_eq!(lookup("F7", Focus::Processes), None);
    assert_eq!(lookup("Enter", Focus::Processes), None);
    assert_eq!(lookup("i", Focus::Processes), Some(Binding::Inspect));
    assert_eq!(lookup("F8", Focus::Processes), Some(Binding::Tree));
}
