// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The reader set each domain's registry was last reconciled with on this
//! replica, so a feed call under unchanged grants writes no registry
//! transaction (#7478).
//!
//! A registry another replica moved since, under a grants copy that differs
//! from this one's, shows as an inactive reader on the read or the
//! acknowledgement, which then reconciles and tries once more. No openEHR
//! spec governs eventing: our own design.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use super::OutboxDomain;

/// The readers each domain's registry was last reconciled with here.
#[derive(Debug, Default)]
pub(crate) struct Registered {
    /// The clinical registry's readers, `None` before its first
    /// reconciliation or after a failed one.
    clinical: Mutex<Option<Vec<String>>>,
    /// The party registry's readers, as `clinical`.
    party: Mutex<Option<Vec<String>>>,
    /// Whether the clinical registry holds a reader the prune has taken no
    /// row from ([`super::Reconciled::kept`]).
    clinical_kept: AtomicBool,
    /// The party registry's, as `clinical_kept`.
    party_kept: AtomicBool,
    /// Where the next judgement of the events withheld from each reader
    /// starts, for a reader with more of them than one read judges.
    withheld_after: Mutex<BTreeMap<String, i64>>,
}

impl Registered {
    fn of(&self, domain: OutboxDomain) -> &Mutex<Option<Vec<String>>> {
        match domain {
            OutboxDomain::Clinical => &self.clinical,
            OutboxDomain::Party => &self.party,
        }
    }

    /// Whether `domain`'s registry was last reconciled with exactly
    /// `readers`, a sorted set.
    pub(crate) fn holds(&self, domain: OutboxDomain, readers: &[String]) -> bool {
        self.of(domain)
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_deref()
            == Some(readers)
    }

    /// Records that `domain`'s registry now holds `readers`, or, with `None`,
    /// that it may not.
    pub(crate) fn set(&self, domain: OutboxDomain, readers: Option<&[String]>) {
        *self
            .of(domain)
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = readers.map(<[String]>::to_vec);
    }

    /// The `seq` after which `reader`'s withheld events are judged next.
    pub(crate) fn withheld_after(&self, reader: &str) -> i64 {
        self.withheld_after
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(reader)
            .copied()
            .unwrap_or_default()
    }

    /// Records that `reader`'s withheld events up to `seq` were judged; `0`
    /// starts over.
    pub(crate) fn set_withheld_after(&self, reader: &str, seq: i64) {
        let mut after = self
            .withheld_after
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if seq == 0 {
            after.remove(reader);
        } else {
            after.insert(reader.to_owned(), seq);
        }
    }

    /// Records whether `domain`'s registry keeps a reader that would resume
    /// without a loss.
    pub(crate) fn set_kept(&self, domain: OutboxDomain, kept: bool) {
        match domain {
            OutboxDomain::Clinical => &self.clinical_kept,
            OutboxDomain::Party => &self.party_kept,
        }
        .store(kept, Ordering::Release);
    }

    /// Records that a reader is granted, so the commits after its grant ends
    /// write their rows until a reconciliation finds no reader kept.
    pub(crate) fn keep(&self) {
        for kept in [&self.clinical_kept, &self.party_kept] {
            if !kept.load(Ordering::Acquire) {
                kept.store(true, Ordering::Release);
            }
        }
    }

    /// Whether either registry keeps a reader that would resume without a
    /// loss.
    pub(crate) fn keeps(&self) -> bool {
        self.clinical_kept.load(Ordering::Acquire) || self.party_kept.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::{OutboxDomain, Registered};

    #[test]
    fn a_reader_is_kept_until_both_registries_keep_none() {
        let registered = Registered::default();
        assert!(!registered.keeps(), "no reader was ever granted");
        registered.keep();
        registered.set_kept(OutboxDomain::Clinical, false);
        assert!(registered.keeps(), "the party registry keeps one");
        registered.set_kept(OutboxDomain::Party, false);
        assert!(!registered.keeps());
    }

    #[test]
    fn a_domain_holds_only_the_set_it_was_last_reconciled_with() {
        let registered = Registered::default();
        let readers = vec!["a".to_owned(), "b".to_owned()];
        assert!(!registered.holds(OutboxDomain::Clinical, &readers));
        registered.set(OutboxDomain::Clinical, Some(&readers));
        assert!(registered.holds(OutboxDomain::Clinical, &readers));
        assert!(!registered.holds(OutboxDomain::Party, &readers));
        assert!(!registered.holds(OutboxDomain::Clinical, &readers[..1]));
        registered.set(OutboxDomain::Clinical, None);
        assert!(!registered.holds(OutboxDomain::Clinical, &readers));
    }
}
