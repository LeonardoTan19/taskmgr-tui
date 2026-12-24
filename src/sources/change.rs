use super::{Change, ServiceSource, SourceError, StartupSource, remaining_ms};
use std::time::Instant;

pub fn apply(
    source: &(impl ServiceSource + StartupSource),
    change: &Change,
    deadline: Instant,
) -> Result<(), SourceError> {
    remaining_ms(deadline)?;
    match change {
        Change::Service { name, start } => source.set_service(name, *start, deadline),
        Change::Startup {
            id,
            enable,
            revision,
        } => {
            if !source
                .writable_startup(id, deadline)?
                .iter()
                .any(|row| row.change.as_ref() == Some(change))
            {
                return Err(SourceError::Changed);
            }
            remaining_ms(deadline)?;
            source.set_startup(id, *enable, *revision, deadline)?;
            let verified = source
                .writable_startup(id, deadline)?
                .into_iter()
                .any(|row| match row.change {
                    Some(Change::Startup {
                        id: key,
                        enable: next,
                        ..
                    }) => key == *id && next != *enable,
                    _ => false,
                });
            if verified {
                Ok(())
            } else {
                Err(SourceError::Changed)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::{Entries, Entry};
    use std::{cell::Cell, time::Duration};

    #[derive(Default)]
    struct Fake {
        writes: Cell<usize>,
        ignore: bool,
    }
    impl StartupSource for Fake {
        fn startup(&self) -> Entries {
            Ok(vec![Entry {
                name: "demo".into(),
                status: "".into(),
                detail: String::new(),
                change: Some(Change::Startup {
                    id: "demo".into(),
                    enable: self.ignore || self.writes.get() == 0,
                    revision: 1,
                }),
            }])
        }
        fn set_startup(&self, _: &str, _: bool, _: u64, _: Instant) -> Result<(), SourceError> {
            self.writes.set(self.writes.get() + 1);
            Ok(())
        }
    }
    impl ServiceSource for Fake {
        fn services(&self) -> Entries {
            unreachable!()
        }
        fn set_service(&self, _: &str, _: bool, _: Instant) -> Result<(), SourceError> {
            Err(SourceError::Denied)
        }
    }
    #[test]
    fn expired_changed_denied_and_unconfirmed_are_distinct() {
        let mut fake = Fake::default();
        let deadline = Instant::now() + Duration::from_secs(3);
        let change = |revision| Change::Startup {
            id: "demo".into(),
            enable: true,
            revision,
        };
        assert_eq!(
            apply(&fake, &change(1), Instant::now()),
            Err(SourceError::Timeout)
        );
        assert_eq!(
            apply(&fake, &change(2), deadline),
            Err(SourceError::Changed)
        );
        assert_eq!(fake.writes.get(), 0);
        fake.ignore = true;
        assert_eq!(
            apply(&fake, &change(1), deadline),
            Err(SourceError::Changed)
        );
        fake.ignore = false;
        fake.writes.set(0);
        assert_eq!(apply(&fake, &change(1), deadline), Ok(()));
        assert_eq!(
            apply(
                &fake,
                &Change::Service {
                    name: "demo".into(),
                    start: false
                },
                deadline
            ),
            Err(SourceError::Denied)
        );
    }
}
