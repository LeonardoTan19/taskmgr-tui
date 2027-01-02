use super::*;
use std::{
    process::{Child, Command, Stdio},
    thread,
    time::Duration,
};

#[test]
fn self_is_visible_but_never_a_target() {
    let mut source = process_source();
    let rows = source.sample(ProcessDemand::List).unwrap();
    assert!(rows.windows(2).all(|w| w[0].key.pid < w[1].key.pid));
    assert!(rows.iter().all(|row| row.cpu_percent.is_none()));
    let me = rows
        .iter()
        .find(|row| row.key.pid == std::process::id())
        .unwrap();
    assert!(me.target().is_none());
    assert!(me.user.as_ref().is_some_and(|user| !user.is_empty()));
    thread::sleep(Duration::from_millis(250));
    let cpu = (0..5)
        .find_map(|attempt| {
            if attempt > 0 {
                thread::sleep(Duration::from_millis(250));
            }
            let next = source
                .sample(ProcessDemand::List)
                .unwrap()
                .into_iter()
                .find(|row| row.key == me.key)?;
            assert!(std::sync::Arc::ptr_eq(
                me.user.as_ref().unwrap(),
                next.user.as_ref().unwrap()
            ));
            next.cpu_percent
        })
        .expect("cpu is reported after warm-up samples");
    assert!((0.0..=100.0).contains(&cpu));
    assert!(!can_target(me.key.pid));
    assert!(!can_target(0));
    assert!(!can_target(1));
}

#[test]
fn discovery_metrics_and_cpu_baseline_do_not_carry_over_to_the_list() {
    let mut source = process_source();
    source.sample(ProcessDemand::List).unwrap();
    let discovered = source.sample(ProcessDemand::Discover).unwrap();
    let me = discovered
        .iter()
        .find(|r| r.key.pid == std::process::id())
        .unwrap();
    let metrics = me.metrics.as_ref().unwrap();
    assert!(metrics.exe.is_some());
    assert!(metrics.virtual_memory > 0);
    let rows = source.sample(ProcessDemand::List).unwrap();
    assert!(
        rows.iter()
            .all(|r| r.cpu_percent.is_none() && r.metrics.is_none())
    );
}

#[test]
fn extended_metrics_follow_the_verified_instance_only() {
    let mut source = process_source();
    let pid = std::process::id();
    let deadline = Instant::now() + Duration::from_secs(4);
    let instance = loop {
        let rows = source.sample(ProcessDemand::List).unwrap();
        assert!(rows.iter().all(|row| row.metrics.is_none()));
        if let Some(id) = rows
            .iter()
            .find(|r| r.key.pid == pid)
            .and_then(|r| r.instance)
        {
            break id;
        }
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(100));
    };
    let demand = ProcessDemand::Details {
        pid,
        instance: Some(instance),
    };
    let rows = source.sample(demand).unwrap();
    let mut extended = rows.iter().filter(|r| r.metrics.is_some());
    let row = extended.next().unwrap();
    assert!(extended.next().is_none());
    assert_eq!(row.key.pid, pid);
    assert!(row.target().is_none());
    let metrics = row.metrics.as_ref().unwrap();
    assert_eq!(metrics.read_bps, None);
    assert_eq!(metrics.write_bps, None);
    let stale = ProcessDemand::Details {
        pid,
        instance: Some(instance ^ 1),
    };
    for mode in [stale, ProcessDemand::List] {
        assert!(
            source
                .sample(mode)
                .unwrap()
                .iter()
                .all(|r| r.metrics.is_none())
        );
    }
}

const CHILD: &str = "TASKMGR_PROCESS_TEST_CHILD";

#[test]
fn isolated_process_fixture() {
    if std::env::var_os(CHILD).is_some() {
        thread::sleep(Duration::from_secs(30));
    }
}

pub(crate) struct TestProcess(pub Child);

impl Drop for TestProcess {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl TestProcess {
    pub fn spawn() -> Self {
        Self(
            Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "sources::tests::isolated_process_fixture"])
                .env(CHILD, "1")
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        )
    }

    pub fn sample(children: &mut [Self]) -> Vec<ProcessRow> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut source = process_source();
        loop {
            let rows = source.sample(ProcessDemand::List).unwrap();
            let selected: Option<Vec<_>> = children
                .iter()
                .map(|child| {
                    rows.iter()
                        .find(|row| row.key.pid == child.0.id() && row.target().is_some())
                        .cloned()
                })
                .collect();
            // Check liveness after sampling so a recycled PID cannot enter the fixture.
            for child in &mut *children {
                assert!(child.0.try_wait().unwrap().is_none());
            }
            if let Some(rows) = selected {
                return rows;
            }
            assert!(
                Instant::now() < deadline,
                "could not identify the test children"
            );
            thread::sleep(Duration::from_millis(100));
        }
    }
}

#[test]
fn stale_or_expired_targets_do_not_terminate_our_child() {
    let mut child = TestProcess::spawn();
    let target = TestProcess::sample(std::slice::from_mut(&mut child))[0]
        .target()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut control = process_control();
    let stale = ProcessTarget {
        instance: target.instance ^ 1,
        ..target
    };
    assert_eq!(
        control.terminate(&target, Instant::now()),
        Err(SourceError::Timeout)
    );
    assert_eq!(
        control.terminate(&stale, deadline),
        Ok(Termination::Skipped)
    );
    assert!(child.0.try_wait().unwrap().is_none());
    assert_eq!(
        control.terminate(&target, deadline),
        Ok(Termination::Exited)
    );
    assert!(!child.0.wait().unwrap().success());
}

#[cfg(windows)]
#[test]
fn scm_enumeration_only_offers_actions_for_stable_service_states() {
    use crate::core::{EntryStatus, ServiceState};
    let rows = Native.services().expect("enumerate local SCM services");
    assert!(!rows.is_empty());
    for row in rows {
        assert!(!row.name.is_empty());
        let EntryStatus::Service { state, .. } = row.status else {
            panic!("expected service status");
        };
        let expected = match state {
            ServiceState::Running => Some(false),
            ServiceState::Stopped => Some(true),
            _ => None,
        };
        assert_eq!(
            row.change,
            expected.map(|start| Change::Service {
                name: row.name,
                start
            })
        );
    }
}

#[test]
fn interactive_profile_is_targeted_and_independent_of_recording() {
    let mut source = process_source();
    let deadline = Instant::now() + Duration::from_secs(4);
    let pid = std::process::id();
    let (mut rows, target) = loop {
        let rows = source
            .sample(ProcessDemand::Details {
                pid,
                instance: None,
            })
            .unwrap();
        let row = rows.iter().find(|r| r.key.pid == pid).unwrap();
        if let Some(instance) = row.instance {
            let target = ProcessTarget {
                key: row.key,
                instance,
            };
            break (rows, target);
        }
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(100));
    };
    let mut inspector = Inspector::default();
    inspector.enrich(
        &mut rows,
        Some(ProcessTarget {
            instance: target.instance ^ 1,
            ..target
        }),
    );
    assert!(
        rows.iter()
            .all(|r| r.metrics.as_ref().is_none_or(|m| m.profile.is_none()))
    );
    inspector.enrich(&mut rows, Some(target));
    inspector.enrich(&mut rows, Some(target));
    let metrics = rows
        .iter()
        .find(|r| r.key.pid == pid)
        .unwrap()
        .metrics
        .as_ref()
        .unwrap();
    let profile = metrics.profile.as_ref().unwrap();
    assert!(profile.exe.is_some() && profile.command.is_some());
    assert_eq!(profile.read_bps.is_some(), profile.disk_error.is_none());
    assert!(metrics.read_bps.is_none());
    assert!(
        rows.iter()
            .filter(|r| r.key.pid != pid)
            .all(|r| r.metrics.is_none())
    );
}
