use super::service::systemctl;
use crate::core::{Change, Entry, EntryStatus, SourceError, StartupInfo};
use crate::sources::revision;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

type Properties<'a> = BTreeMap<&'a str, &'a str>;

// A slash cannot occur in an XDG desktop filename.
pub(super) const PREFIX: &str = "systemd/user/";
const PROPERTIES: &str = "--property=Id,LoadState,FragmentPath,UnitFileState,ActiveState,SubState,ExecStart,Wants,Requires,BindsTo,WantedBy,RequiredBy,DropInPaths,NeedDaemonReload";

fn valid_name(name: &str) -> bool {
    !name.contains(['/', '*', '?', '[', ']', '\0'])
        && !name.contains("@.")
        && name.rsplit_once('.').is_some_and(|(stem, kind)| {
            !stem.is_empty() && matches!(kind, "service" | "timer" | "socket" | "path")
        })
}

pub(super) fn current(name: &str, deadline: Instant) -> Result<Vec<Entry>, SourceError> {
    if !valid_name(name) {
        return Err(SourceError::Changed);
    }
    parse(&systemctl(
        &["--user", "show", "--all", PROPERTIES, "--", name],
        deadline,
    )?)
}

// apply() checks the exact revision immediately before this call and verifies
// the opposite change afterwards. Never start/stop or unmask a unit here.
pub(super) fn set(name: &str, enable: bool, deadline: Instant) -> Result<(), SourceError> {
    if !valid_name(name) {
        return Err(SourceError::Changed);
    }
    systemctl(
        &[
            "--user",
            if enable { "enable" } else { "disable" },
            "--",
            name,
        ],
        deadline,
    )?;
    Ok(())
}

fn action(name: &str, state: &str, unit: &Properties<'_>) -> Result<Change, &'static str> {
    let enable = match state {
        "enabled" => false,
        "disabled" => true,
        "static" => return Err("startup.reason.static"),
        "generated" | "transient" => return Err("startup.reason.generated"),
        "masked" | "masked-runtime" => return Err("startup.reason.masked"),
        "enabled-runtime" | "linked-runtime" => return Err("startup.reason.runtime"),
        _ => return Err("startup.reason.systemd"),
    };
    if !valid_name(name)
        || unit.get("LoadState") != Some(&"loaded")
        || unit.get("NeedDaemonReload") == Some(&"yes")
    {
        return Err("startup.reason.reload");
    }
    let path = unit.get("FragmentPath").ok_or("startup.reason.reload")?;
    let meta = std::fs::metadata(path).map_err(|_| "startup.reason.reload")?;
    if !meta.is_file() {
        return Err("startup.reason.reload");
    }
    let id = format!("{PREFIX}{name}");
    let revision = revision((
        &id,
        state,
        path,
        meta.len(),
        meta.modified().ok(),
        unit.get("DropInPaths"),
        unit.get("ExecStart"),
    ));
    Ok(Change::Startup {
        id,
        enable,
        revision,
    })
}

fn parse(text: &str) -> Result<Vec<Entry>, SourceError> {
    let units = text
        .trim()
        .split("\n\n")
        .filter(|s| !s.is_empty())
        .map(|block| {
            let fields: Properties = block
                .lines()
                .filter_map(|line| line.split_once('='))
                .collect();
            Ok((*fields.get("Id").ok_or(SourceError::Io)?, fields))
        })
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    // Follow activation dependencies only. Ordering (After=) does not pull a unit in.
    let mut pending = vec!["default.target", "graphical-session.target"];
    let mut linked = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if let Some(unit) = units.get(id)
            && linked.insert(id)
        {
            for key in ["Wants", "Requires", "BindsTo"] {
                if let Some(value) = unit.get(key) {
                    pending.extend(value.split_whitespace());
                }
            }
        }
    }
    let mut rows = Vec::new();
    for (id, unit) in units {
        if id.ends_with(".target") || unit.get("LoadState") == Some(&"not-found") {
            continue;
        }
        let get = |key| unit.get(key).copied().unwrap_or("-");
        let state = unit
            .get("UnitFileState")
            .copied()
            .filter(|s| !s.is_empty())
            .unwrap_or("unknown");
        let change = action(id, state, &unit);
        rows.push(Entry {
            name: id.into(),
            detail: get("FragmentPath").into(),
            status: EntryStatus::Startup(Box::new(StartupInfo {
                source: "systemd",
                scope: "user",
                state: state.into(),
                command: get("ExecStart").into(),
                context: format!(
                    "UnitFileState={state}  ActiveState={}  SubState={}  default/graphical-session.target={}  WantedBy={}  RequiredBy={}",
                    get("ActiveState"), get("SubState"), linked.contains(id), get("WantedBy"), get("RequiredBy")
                ),
                reason: change.as_ref().err().copied(),
            })),
            change: change.ok(),
        });
    }
    Ok(rows)
}

pub(super) fn collect(rows: &mut Vec<Entry>) {
    let deadline = Instant::now() + Duration::from_secs(5);
    // Globs alone omit installed units that are not loaded by the user manager.
    let files = systemctl(
        &[
            "--user",
            "list-unit-files",
            "--type=service,socket,timer,path,target",
            "--full",
        ],
        deadline,
    );
    let mut args = vec![
        "--user",
        "show",
        "--all",
        PROPERTIES,
        "--",
        "default.target",
        "*.target",
        "*.service",
        "*.socket",
        "*.timer",
        "*.path",
    ];
    if let Ok(text) = &files {
        args.extend(
            text.lines()
                .filter_map(|line| line.split_whitespace().next())
                .filter(|name| !name.contains("@.") && !name.contains(['*', '?', '['])),
        );
    }
    let result = systemctl(&args, deadline);
    match result.and_then(|text| parse(&text)) {
        Ok(units) => {
            rows.extend(units);
            if let Err(e) = files {
                rows.push(Entry::missing("systemd --user list-unit-files".into(), e));
            }
        }
        Err(e) => rows.push(Entry::missing("systemd --user".into(), e)),
    }
}

#[test]
fn login_edges_are_independent_of_enablement_and_activity() {
    let rows = parse("Id=default.target\nWants=apps.target\n\nId=apps.target\nRequires=a.service default.target\n\nId=a.service\nUnitFileState=disabled\nActiveState=active\nExecStart=/app --arg=value\n\nId=b.timer\nUnitFileState=enabled\nActiveState=inactive").unwrap();
    let a = rows[0].startup_info().unwrap();
    assert_eq!(a.state, "disabled");
    assert!(a.context.contains("target=true") && a.context.contains("ActiveState=active"));
    assert_eq!(a.command, "/app --arg=value");
    assert!(
        rows[1]
            .startup_info()
            .unwrap()
            .context
            .contains("target=false")
    );
    assert!(rows.iter().all(|row| row.change.is_none()));
}

#[test]
fn only_persistent_states_offer_changes_and_the_revision_tracks_the_file() {
    let file = std::env::temp_dir().join(format!(
        "taskmgr-unit-{}-{}.service",
        std::process::id(),
        revision(Instant::now())
    ));
    let read = |state: &str| {
        parse(&format!("Id=demo.service\nLoadState=loaded\nFragmentPath={}\nUnitFileState={state}\nActiveState=active",file.display())).unwrap().remove(0)
    };
    std::fs::write(&file, "[Install]\nWantedBy=default.target").unwrap();
    let change = read("disabled").change.unwrap();
    assert!(
        matches!(&change,Change::Startup{id,enable:true,..} if id=="systemd/user/demo.service")
    );
    assert!(matches!(
        read("enabled").change,
        Some(Change::Startup { enable: false, .. })
    ));
    for state in [
        "static",
        "generated",
        "masked",
        "enabled-runtime",
        "masked-runtime",
        "transient",
        "indirect",
        "linked",
        "future-state",
    ] {
        let row = read(state);
        assert_eq!(row.status.code(), state);
        assert!(row.change.is_none() && row.startup_info().unwrap().reason.is_some());
    }
    std::fs::write(&file, "[Install]\nWantedBy=graphical-session.target").unwrap();
    assert_ne!(change, read("disabled").change.unwrap());
    std::fs::remove_file(&file).unwrap();
    assert!(read("disabled").change.is_none());
    for name in [
        "../demo.service",
        "*.service",
        "test@.service",
        "login.target",
        "demo.desktop",
    ] {
        assert!(!valid_name(name));
    }
}

#[test]
#[ignore = "requires a live systemd user bus"]
fn live_user_units_match_individual_queries() {
    let mut rows = Vec::new();
    collect(&mut rows);
    let mut states = BTreeMap::new();
    let mut writable = 0;
    for row in &rows {
        assert!(row.startup_info().is_some());
        *states.entry(row.status.code()).or_insert(0) += 1;
        if let Some(change) = &row.change {
            let fresh = current(&row.name, Instant::now() + Duration::from_secs(5)).unwrap();
            assert!(fresh.iter().any(|r| r.change.as_ref() == Some(change)));
            writable += 1;
        }
    }
    println!("Unit file states {states:?}, writable candidates {writable}");
}
