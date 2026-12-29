// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Who a query reads for: the EHRs whose `EHR_ACCESS` settings it reads rows
//! of, and whether a demographic query serves the policy parties.

use std::sync::Arc;

use crate::service::ehr::access_exclusions::EXCLUSIONS;
use crate::service::ehr::access_view::MARKING;

/// The EHRs whose `EHR_ACCESS` settings a query may read rows of.
///
/// The service derives it from the caller and the settings' gate-keepers
/// (`crate::service::ehr::access_rule`), and the SQL generator applies it to
/// the head row of every versioned-object source, so a restriction stays
/// invisible to a provider (EHDS Art. 8). No openEHR spec governs who reads
/// the settings: our own design.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum EhrAccessReaders {
    /// Every EHR's: the controller, an administrator.
    #[default]
    Every,
    /// Every EHR's whose settings hold no exclusions of the controller: the
    /// subject in their own EHR.
    Unexcluded,
    /// Every EHR's whose settings hold no exclusions of the controller,
    /// without the marking: a gate-keeper who is not the subject, in the one
    /// EHR a query is pinned to.
    UnexcludedWithoutMarking,
    /// Only the EHRs whose settings name the caller a gate-keeper, judged
    /// per settings class, and hold no exclusions of the controller, without
    /// the marking.
    Only(Arc<crate::access_eval::class::Keepers>),
}

impl EhrAccessReaders {
    /// The members of the settings the query serves without: the marking,
    /// which only the subject and the controller read, and the exclusions,
    /// which only the controller reads (draft access control, The Decision
    /// Procedure, Reading and Writing the Settings, items 2 and 3; #6165).
    ///
    /// The statement leaves out an EHR whose current settings hold
    /// exclusions; an earlier version may hold exclusions the controller has
    /// ended since, and it is served without them, as a read by version is.
    #[must_use]
    pub fn withheld(&self) -> &'static [&'static str] {
        match self {
            Self::Every => &[],
            Self::Unexcluded => &[EXCLUSIONS],
            Self::UnexcludedWithoutMarking | Self::Only(_) => &[MARKING, EXCLUSIONS],
        }
    }
}

/// Which parties a demographic query serves: whether the policy parties
/// ([`crate::party_binding::policy`]) are among them, and whether the caller
/// reads any party but their own.
///
/// The service decides it per request: only an administrator reads a policy
/// party, through the Demographic API (`party_binding::protect::check_read`)
/// and through AQL alike, and a caller confined to one record reads the party
/// their login is bound to. No openEHR spec governs who reads a party, and
/// QUERY master03 §FROM gives semantics to the clinical repository only: our
/// own design.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicyParties {
    /// Every party is served: an administrator's query, or one on a
    /// deployment whose mapping recognises no policy party.
    Served,
    /// The query leaves out every version of a party that ever had a policy
    /// version ([`crate::party_binding::policy_mark`]): its head row carries
    /// the mark (`vo_head.policy_party_at`) the commit of such a version sets.
    Hidden,
    /// The query serves this party alone, as [`Self::Hidden`] serves it, and
    /// none when the login is bound to no party of this store.
    Own(Option<uuid::Uuid>),
}

impl PolicyParties {
    /// What the running request reads under `mapping`: a confined caller's
    /// ([`crate::access_eval::procedure::Caller::confined`]) reads their own
    /// party, whatever the gate before it decided; else the policy parties are
    /// hidden when the mapping recognises them and the request is no
    /// administrator's (`party_binding::protect::administrator`).
    #[must_use]
    pub fn of_request(mapping: &crate::party_binding::BindingMapping) -> Self {
        if let Some(access) = crate::access_eval::condition::current()
            && access.caller().confined()
        {
            // NOTE: our own design, the binding names a party of this store by its container, and
            // an id that is no UUID names none, so the caller has no own party here.
            let own = access.caller().party.as_deref();
            Self::Own(own.and_then(|party| party.parse().ok()))
        } else if mapping.names_policy() && !crate::party_binding::protect::administrator(mapping) {
            Self::Hidden
        } else {
            Self::Served
        }
    }
}

/// The care relationships a demographic query rooted at
/// `PARTY_RELATIONSHIP` may serve, decided per subject (draft access control
/// package, ITS-REST Resources, Care Relationships).
///
/// A care relationship is the standalone `under_care_of`
/// `PARTY_RELATIONSHIP`. The default serves none: every version of a
/// container one of whose versions names that code is left out. No openEHR
/// spec governs who reads a care relationship through AQL: our own design
/// over the draft package (#7205, #7223).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum CareRelationships {
    /// None.
    #[default]
    Hidden,
    /// Those whose subject is one of `persons` or whose provider is one of
    /// `providers`, by the care fact of the container's head, but none of
    /// `refused`: the care relationships of a caller who reads only the
    /// subjects it cares for and those of the providers it writes for.
    Bounded {
        /// The subjects the caller may read, by their `PERSON`.
        persons: Arc<[uuid::Uuid]>,
        /// The providers the caller writes care relationships for, each as
        /// its `(issuer, id)`.
        providers: Arc<[(String, String)]>,
        /// The containers judged since and refused.
        refused: Arc<[uuid::Uuid]>,
    },
    /// Every one but the containers `refused`, which a judgement of what
    /// the statement served refused.
    Open {
        /// The refused containers.
        refused: Arc<[uuid::Uuid]>,
    },
}
