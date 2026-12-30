// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! How much one operational template or flat form may copy.
//!
//! A `use_node` reference, a `use_archetype` filler and a second redefinition of one node
//! each stand for a copy (`AM/docs/OPT2/master03-opt_raw.adoc` §Flattening;
//! `AM/docs/ADL2/master09.05-specialisation_cadl_objects.adoc`). A copy can hold what is
//! copied again, so the result has no measure in the size of its sources. The
//! specifications set no limit: this one is our own design.

use std::io;

use serde::Serialize;

/// The most that is copied, in bytes of canonical JSON, where a repository names no other
/// limit.
///
/// The largest of 731 operational templates read holds 167 archetypes with 7 784 nodes
/// together, some 4 MiB, and the archetypes of the one with the most text hold 2.4 MB of
/// terminology. The path of each node of an operational template counts too, for its Web
/// Template states them all.
pub const MAX_COPIED_BYTES: usize = 32 * 1024 * 1024;

/// An operational template or a flat form copies more than its limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("its references and redefinitions copy more than {limit} bytes")]
pub struct TooManyCopies {
    /// The most bytes that may be copied.
    pub limit: usize,
}

/// The bytes that may still be copied for one result.
#[derive(Debug)]
pub(crate) struct Copies {
    left: usize,
    limit: usize,
}

impl Copies {
    pub(crate) const fn up_to(limit: usize) -> Self {
        Self { left: limit, limit }
    }

    /// Counts `bytes`.
    pub(crate) fn take(&mut self, bytes: usize) -> Result<(), TooManyCopies> {
        let limit = self.limit;
        self.left = self
            .left
            .checked_sub(bytes)
            .ok_or(TooManyCopies { limit })?;
        Ok(())
    }

    /// Counts `copied`, with all it holds, by the length of its canonical JSON.
    pub(crate) fn count<T: Serialize>(&mut self, copied: &T) -> Result<(), TooManyCopies> {
        let limit = self.limit;
        // NOTE: our own design, only the writer below refuses: a parsed definition or
        // terminology always serializes.
        serde_json::to_writer(self, copied).map_err(|_refused| TooManyCopies { limit })
    }
}

/// Keeps nothing of what is written and refuses what goes over the limit.
impl io::Write for Copies {
    fn write(&mut self, written: &[u8]) -> io::Result<usize> {
        self.take(written.len()).map_err(io::Error::other)?;
        Ok(written.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
