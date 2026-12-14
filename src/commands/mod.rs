mod executor;
mod policy;

use crate::core::{ProcessTarget, SourceError, Termination};

pub use executor::Executor;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmitError {
    ReadOnly,
    Full,
    Closed,
}

#[derive(Debug)]
pub struct CommandDone {
    pub target: ProcessTarget,
    pub result: Result<Termination, SourceError>,
}
