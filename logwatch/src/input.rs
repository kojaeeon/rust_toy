//! Give the viewer the same batch format for local files and SSH streams.

use anyhow::Result;

use crate::{
    ssh_tail::SshTail,
    tail::{Batch, Tail},
};

pub enum LogInput {
    Local(Tail),
    Ssh(SshTail),
}

impl From<Tail> for LogInput {
    fn from(tail: Tail) -> Self {
        Self::Local(tail)
    }
}

impl LogInput {
    pub(crate) fn poll(&mut self) -> Result<Vec<(u64, Batch)>> {
        match self {
            Self::Local(tail) => {
                let batch = tail.poll()?;
                Ok(vec![(tail.generation, batch)])
            }
            Self::Ssh(tail) => Ok(tail.poll()),
        }
    }

    pub(crate) fn clear_partial(&mut self) {
        match self {
            Self::Local(tail) => tail.clear_partial(),
            Self::Ssh(tail) => tail.clear_partial(),
        }
    }

    pub(crate) fn counters(&self) -> (u64, u64, u64) {
        match self {
            Self::Local(tail) => (tail.generation, tail.replacements, tail.oversized_lines),
            Self::Ssh(tail) => tail.counters(),
        }
    }
}
