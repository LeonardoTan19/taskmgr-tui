mod executor;
mod policy;

use crate::core::{Change, Domain, ProcessTarget, SourceError, Termination};

pub use executor::Executor;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmitError {
    ReadOnly,
    Full,
    Closed,
}

#[derive(Debug)]
pub enum CommandDone {
    Processes(Vec<(ProcessTarget, Result<Termination, SourceError>)>),
    Changed(Change, Result<(), SourceError>),
}

impl CommandDone {
    pub fn domain(&self) -> Domain {
        match self {
            Self::Processes(_) => Domain::Processes,
            Self::Changed(change, _) => change.domain(),
        }
    }
    #[cfg(test)]
    fn results(&self) -> &[(ProcessTarget, Result<Termination, SourceError>)] {
        match self {
            Self::Processes(results) => results,
            _ => panic!(),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Request {
    Processes(Vec<ProcessTarget>),
    Change(Change),
}
impl From<Vec<ProcessTarget>> for Request {
    fn from(v: Vec<ProcessTarget>) -> Self {
        Self::Processes(v)
    }
}
