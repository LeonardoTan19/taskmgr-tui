use super::*;
use crate::{
    commands::{CommandDone, Executor, SubmitError},
    core::{SourceError, Termination},
    sources::{TestProcess, process_control},
};
use crossterm::event::KeyCode::{Char, Esc};

fn show(state: &mut State, rows: &[ProcessRow]) {
    let mut snapshot = Snapshot::default();
    snapshot.processes.state = SampleState::Ready;
    snapshot.processes.data = Some(rows.to_vec().into());
    draw(state, snapshot, 120);
}

fn confirm(state: &mut State, expected: &[ProcessTarget], outcome: Termination) {
    let Effect::Submit(Request::Processes(targets)) = press(state, Char('y')) else {
        panic!("expected a confirmed process request");
    };
    // Check the entire allowlist before invoking native process control.
    assert_eq!(targets, expected);
    let CommandDone::Processes(results) = Executor::execute_processes(targets, process_control)
    else {
        unreachable!()
    };
    assert_eq!(
        results,
        expected
            .iter()
            .map(|&t| (t, Ok(outcome)))
            .collect::<Vec<_>>()
    );
}

#[test]
fn readonly_and_cancel_leave_the_target_running() {
    let mut children = [TestProcess::spawn()];
    let rows = TestProcess::sample(&mut children);
    let mut state = State::default();
    show(&mut state, &rows);
    let target = displayed_target(&state);
    let executor = Executor::start(true).unwrap();
    assert_eq!(executor.submit(vec![target]), Err(SubmitError::ReadOnly));
    executor.stop().unwrap();

    for key in ['x', 'X'] {
        let action = lookup(&state, Char(key)).unwrap();
        assert!(matches!(state.dispatch(action, true), Effect::Notice(_)));
        assert!(state.pending.is_none());
        for readonly in [false, true] {
            assert_eq!(press(&mut state, Char(key)), Effect::Redraw);
            show(&mut state, &rows);
            assert!(state.pending.is_some());
            if readonly {
                assert!(matches!(
                    state.dispatch(Action::Confirm, true),
                    Effect::Notice(_)
                ));
            } else {
                assert_eq!(press(&mut state, Esc), Effect::Redraw);
            }
            assert!(state.pending.is_none());
            assert!(children[0].0.try_wait().unwrap().is_none());
        }
    }
}

#[test]
fn exit_during_confirmation_skips_the_original_instance() {
    let mut children = [TestProcess::spawn(), TestProcess::spawn()];
    let rows = TestProcess::sample(&mut children);
    let mut state = State::default();
    show(&mut state, &rows[..1]);
    let original = displayed_target(&state);
    press(&mut state, Char('x'));
    children[0].0.kill().unwrap();
    children[0].0.wait().unwrap();
    show(&mut state, &rows[1..]);
    confirm(&mut state, &[original], Termination::Skipped);
    assert!(children[1].0.try_wait().unwrap().is_none());
}

#[test]
fn single_and_tree_actions_keep_their_scope_after_reordering() {
    // Own and reap every child directly. Only the parent links are synthetic.
    let mut children = [(); 5].map(|_| TestProcess::spawn());
    // The default view sorts by PID. Insert the lowest PID during confirmation
    // so the selected row moves even on systems that allocate PIDs out of order.
    let first = (0..children.len())
        .min_by_key(|&i| children[i].0.id())
        .unwrap();
    children[..=first].rotate_right(1);
    let mut rows = TestProcess::sample(&mut children);
    let (other, chain) = rows.split_first_mut().unwrap();
    for i in 1..chain.len() {
        chain[i].parent = Some(chain[i - 1].key.pid);
    }
    let targets: Vec<_> = chain.iter().map(|r| r.target().unwrap()).collect();
    for (key, start) in [('x', 0), ('X', 1)] {
        let mut state = State::default();
        show(&mut state, &chain[start..=start]);
        assert_eq!(displayed_target(&state), targets[start]);
        show(&mut state, &chain[start..]);
        assert_eq!(displayed_target(&state), targets[start]);
        assert_eq!(press(&mut state, Char(key)), Effect::Redraw);
        let count = (key == 'X').then_some(3);
        assert!(matches!(state.pending.as_ref().unwrap().dialog(),
            Dialog::Process(root, size) if root.target() == Some(targets[start]) && size == count));
        let mut refreshed = chain[start..].to_vec();
        refreshed.insert(0, other.clone());
        show(&mut state, &refreshed);
        if key == 'x' {
            confirm(&mut state, &targets[..1], Termination::Exited);
            for child in &mut children[2..] {
                assert!(child.0.try_wait().unwrap().is_none());
            }
        } else {
            confirm(
                &mut state,
                &[targets[3], targets[2], targets[1]],
                Termination::Exited,
            );
        }
        assert!(children[0].0.try_wait().unwrap().is_none());
    }
    for child in &mut children[1..] {
        assert!(!child.0.wait().unwrap().success());
    }
}

#[test]
fn permission_failure_identifies_the_target_and_reason() {
    let target = process(1).target().unwrap();
    let done = CommandDone::Processes(vec![(target, Err(SourceError::Denied))]);
    let message = crate::app::messages::result_message(done);
    assert!(message.contains(&target.key.pid.to_string()));
    assert!(message.contains(&SourceError::Denied.to_string()));
}
