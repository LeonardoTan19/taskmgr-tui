use super::store::Inspection;
use crate::{
    core::{ProcessTarget, SourceError},
    sources::{self, traffic::Counters},
};
use std::{
    collections::HashMap,
    hash::Hash,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Clone, Debug)]
pub struct Traffic {
    pub target: ProcessTarget,
    pub generation: u64,
    pub rates: Result<Option<[u64; 2]>, SourceError>,
}

impl super::worker::SampleSize for Traffic {
    fn size(&self) -> usize {
        1
    }
}
impl super::history::Project<()> for Traffic {
    fn project(&self, _: &mut Arc<[String]>) {}
}

// Only sockets visible at both ends have a known delta. Never subtract
// process-wide sums: a closing socket would erase bytes from other sockets.
fn rates<K: Eq + Hash>(
    old: &HashMap<K, [u64; 2]>,
    new: &HashMap<K, [u64; 2]>,
    elapsed: Duration,
) -> Option<[u64; 2]> {
    let mut total = [0u128; 2];
    let mut matched = old.is_empty() && new.is_empty();
    for (id, now) in new {
        let Some(last) = old.get(id) else { continue };
        matched = true;
        for i in 0..2 {
            total[i] += u128::from(now[i].checked_sub(last[i])?);
        }
    }
    if !matched {
        return None;
    }
    let rate = |bytes: u128| {
        bytes
            .checked_mul(1_000_000_000)?
            .checked_div(elapsed.as_nanos())?
            .try_into()
            .ok()
    };
    Some([rate(total[0])?, rate(total[1])?])
}

pub(super) fn sampler(
    request: Arc<Mutex<Inspection>>,
) -> impl FnMut(Duration) -> Result<Traffic, SourceError> {
    let mut previous: Option<(u64, Instant, Counters)> = None;
    move |interval| {
        let (target, generation) = {
            let r = request.lock().unwrap();
            (r.target.ok_or(SourceError::Cancelled)?, r.generation)
        };
        let last = previous.take();
        let read = || {
            if !sources::verified(target) {
                return Err(SourceError::Changed);
            }
            let counters = sources::traffic::sample(target.key.pid)?;
            if !sources::verified(target) {
                return Err(SourceError::Changed);
            }
            let now = Instant::now();
            let result = last.and_then(|(id, time, old)| {
                let dt = now.duration_since(time);
                if id != generation || !super::diff::continuous(dt, interval) {
                    return None;
                }
                rates(&old, &counters, dt)
            });
            previous = Some((generation, now, counters));
            Ok(result)
        };
        Ok(Traffic {
            target,
            generation,
            rates: read(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_surviving_sockets_contribute_and_resets_leave_gaps() {
        let old = HashMap::from([(1, [10, 90]), (2, [5000, 6000]), (3, [1, 1])]);
        let new = HashMap::from([(1, [50, 100]), (4, [9999, 9999]), (3, [5, 1])]);
        let dt = Duration::from_millis(500);
        assert_eq!(rates(&old, &new, dt), Some([88, 20]));
        assert_eq!(rates(&new, &old, dt), None);
        assert_eq!(rates(&old, &HashMap::new(), dt), None);
        assert_eq!(rates(&new, &new, dt), Some([0, 0]));
        assert_eq!(rates(&new, &new, Duration::ZERO), None);
    }
}
