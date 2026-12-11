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
}

#[cfg(test)]
mod tests {
    use super::{OutboxDomain, Registered};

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
