// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Whether a document is a sender's, whose defects a reader refuses, or a
//! stored one, which it reads.
//!
//! A defect is a member left out that every published artefact demands and the
//! rest of the document still implies, or something said beside what a type can
//! hold.
//!
//! No openEHR specification governs this: our own design. A sender is refused
//! such a document, and what a store holds already is read, because a record
//! nobody can open is worse than one that leaves a member out. The generated
//! readers serve both, so the code that reads for a sender holds a
//! [`SenderGuard`]; without one an omission reads as what it implies.

use std::cell::Cell;
use std::marker::PhantomData;

thread_local! {
    static REFUSED: Cell<bool> = const { Cell::new(false) };
}

/// A document of a sender being read on this thread; dropping it ends that.
#[derive(Debug)]
#[must_use = "an omission is refused only while the guard is held"]
pub struct SenderGuard {
    before: bool,
    // The guard speaks for one thread, so it stays on it.
    thread: PhantomData<*const ()>,
}

impl Drop for SenderGuard {
    fn drop(&mut self) {
        REFUSED.with(|refused| refused.set(self.before));
    }
}

/// Refuses an omission on this thread while the guard is held.
pub fn from_sender() -> SenderGuard {
    SenderGuard {
        before: REFUSED.with(|refused| refused.replace(true)),
        thread: PhantomData,
    }
}

/// Whether a sender's document is being read on this thread, so what its type
/// cannot hold is refused; what a store holds already is read without it.
#[must_use]
pub fn sender_is_read() -> bool {
    REFUSED.with(Cell::get)
}

/// `stated`, or what its omission implies; `None` where the omission is refused.
#[must_use]
pub fn read(stated: Option<bool>, implied: bool) -> Option<bool> {
    stated.or_else(|| (!sender_is_read()).then_some(implied))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_omission_is_refused_while_a_sender_is_read() {
        assert_eq!(read(None, true), Some(true));
        let outer = from_sender();
        assert_eq!(read(None, true), None);
        assert_eq!(read(Some(false), true), Some(false));
        drop(from_sender());
        assert_eq!(read(None, true), None, "the outer guard is still held");
        drop(outer);
        assert_eq!(read(None, false), Some(false));
    }
}
