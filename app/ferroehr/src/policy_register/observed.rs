// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The policy and definition revisions a request's own statements read
//! (#6251).
//!
//! A statement that judges an EHR selects its settings revision from
//! `access_revision_of`, and with it the policy and definition revisions, at
//! the snapshot of the rows it reads. A request whose policy copies are
//! confirmed after it ran pins the revisions its copies held when it was
//! admitted, takes from here the newest revisions its statements saw, and its
//! answer leaves only when the pinned revisions hold them: a copy brought up to
//! date for another request meanwhile proves nothing of this one's decision. A write judges
//! its gate read's revisions before it writes, and a run that committed a
//! write is never run again (#6256). A party statement, whose schema holds no
//! policy, reads them through `clinical_door.policy_revisions()` where the two
//! domains share a database (#6320). No openEHR spec governs the copies: our
//! own design.

use std::cell::Cell;
use std::future::Future;

/// The newest policy and definition revisions a request's statements read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Observed {
    /// The newest `policy_revision` read.
    pub policy: i64,
    /// The newest `definition_revision` read.
    pub definitions: i64,
}

/// What a request's run rests on and left: the revisions its copies held when
/// it was admitted, the newest its statements read, and whether it committed a
/// write.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Seen {
    /// The revisions the copies were confirmed at before the run took any of
    /// them, which every decision of the run holds at least.
    pub decided_on: Observed,
    /// The newest revisions read; `None` when no statement read them.
    pub observed: Option<Observed>,
    /// Whether the run committed a write, which must never run again.
    pub wrote: bool,
    /// Whether a write the run judged on its copies alone found its store
    /// moved and wrote nothing, so the run is dropped and runs again on the
    /// path that reads the store first (#7658).
    pub again: bool,
}

tokio::task_local! {
    static SEEN: Cell<Seen>;
    /// Set while a request's statements run on the party pool of a service
    /// whose party roles may run `clinical_door.policy_revisions()` (#6320).
    static DOOR: ();
}

/// Runs `fut`, decided on copies that held `decided_on`, gathering the
/// revisions its statements read and whether it committed a write, and returns
/// them with its output.
///
/// `decided_on` is read before `fut` takes a policy copy
/// (`FerroEhrService::copies_revisions`), so it is never newer than one.
pub async fn scope<F: Future>(decided_on: Observed, fut: F) -> (F::Output, Seen) {
    let seen = Seen {
        decided_on,
        ..Seen::default()
    };
    SEEN.scope(Cell::new(seen), async move {
        let output = fut.await;
        (output, SEEN.with(Cell::get))
    })
    .await
}

/// Runs `fut`, statements on the party pool, through the clinical door when
/// `open`.
///
/// Each statement that confirms a request's policy copies then reads the
/// policy and definition revisions through `clinical_door.policy_revisions()`:
/// the two domains share a database and the party roles may run it (#6320).
pub async fn through_clinical_door<F: Future>(open: bool, fut: F) -> F::Output {
    if open {
        DOOR.scope((), fut).await
    } else {
        fut.await
    }
}

/// Whether a statement of the running request reads the revisions through
/// the clinical door.
///
/// It does on the party pool behind an open door ([`through_clinical_door`]),
/// inside a [`scope`] that confirms the copies after it ran.
#[must_use]
pub fn reads_clinical_door() -> bool {
    DOOR.try_with(|()| ()).is_ok() && SEEN.try_with(|_| ()).is_ok()
}

/// Whether the running request confirms its policy copies after it ran: it
/// runs inside a [`scope`].
pub(crate) fn confirming_after() -> bool {
    SEEN.try_with(|_| ()).is_ok()
}

/// What the running request rests on and read so far; `None` outside a
/// [`scope`] or before any statement read the revisions.
pub(crate) fn current() -> Option<Seen> {
    SEEN.try_with(Cell::get)
        .ok()
        .filter(|seen| seen.observed.is_some())
}

/// The revisions a write of the running request may be judged on with its
/// copies alone (#7658), those it was admitted on.
///
/// `None` outside a [`scope`], whose run is dropped and run again when the
/// store moved under it, and in that run's second attempt.
pub(crate) fn judged_unread_on() -> Option<Observed> {
    SEEN.try_with(Cell::get)
        .ok()
        .filter(|seen| !seen.again)
        .map(|seen| seen.decided_on)
}

/// Notes that the running request's write, judged on its copies alone, found
/// its store moved and wrote nothing, so its run is dropped and run again
/// (#7658); outside a [`scope`] nothing is noted.
pub(crate) fn run_again() {
    // NOTE: tokio LocalKey::try_with, outside a scope no request runs again.
    let _outside = SEEN.try_with(|seen| {
        seen.set(Seen {
            wrote: false,
            again: true,
            ..seen.get()
        });
    });
}

/// Notes that the running request's write landed nothing after all: its
/// guarded statement refused it (#6256), so the request may run again.
pub(crate) fn not_written() {
    let _outside = SEEN.try_with(|seen| {
        seen.set(Seen {
            wrote: false,
            ..seen.get()
        });
    });
}

/// Notes that the running request committed a write; outside a [`scope`]
/// nothing is noted.
pub(crate) fn wrote() {
    // NOTE: tokio LocalKey::try_with, outside a scope no request confirms after it ran.
    let _outside = SEEN.try_with(|seen| {
        seen.set(Seen {
            wrote: true,
            ..seen.get()
        });
    });
}

/// Notes that a statement of the running request read `policy` and
/// `definitions`; outside a [`scope`] nothing is noted.
pub(crate) fn observe(policy: i64, definitions: i64) {
    // NOTE: tokio LocalKey::try_with, outside a scope no request confirms after it ran.
    let _outside = SEEN.try_with(|seen| {
        let held = seen.get();
        let next = match held.observed {
            Some(held) => Observed {
                policy: held.policy.max(policy),
                definitions: held.definitions.max(definitions),
            },
            None => Observed {
                policy,
                definitions,
            },
        };
        seen.set(Seen {
            observed: Some(next),
            ..held
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_newest_revisions_read_are_kept() {
        let ((), seen) = scope(Observed::default(), async {
            observe(3, 7);
            observe(5, 6);
        })
        .await;
        assert_eq!(
            seen.observed,
            Some(Observed {
                policy: 5,
                definitions: 7
            })
        );
        assert!(!seen.wrote, "nothing was written");
    }

    #[tokio::test]
    async fn a_write_is_kept_beside_the_revisions_read() {
        let ((), seen) = scope(Observed::default(), async {
            observe(2, 3);
            assert_eq!(
                current().and_then(|seen| seen.observed),
                Some(Observed {
                    policy: 2,
                    definitions: 3
                })
            );
            wrote();
        })
        .await;
        assert!(seen.wrote, "the write is kept");
        assert_eq!(current(), None, "outside a scope nothing is read");
    }

    #[tokio::test]
    async fn nothing_read_is_none_and_outside_a_scope_nothing_is_kept() {
        observe(1, 1);
        let ((), seen) = scope(Observed::default(), async {}).await;
        assert_eq!(seen, Seen::default());
    }

    #[tokio::test]
    async fn a_write_that_found_its_store_moved_runs_again_once() {
        assert_eq!(
            judged_unread_on(),
            None,
            "outside a scope no run is dropped"
        );
        let admitted = Observed {
            policy: 4,
            definitions: 9,
        };
        let ((), seen) = scope(admitted, async {
            observe(5, 9);
            assert_eq!(
                judged_unread_on(),
                Some(admitted),
                "judged on what admitted it, not on what it read"
            );
            wrote();
            run_again();
            assert_eq!(
                judged_unread_on(),
                None,
                "the run is judged on the store from here"
            );
        })
        .await;
        assert!(seen.again, "the run is dropped");
        assert!(!seen.wrote, "nothing was written");
    }
}
