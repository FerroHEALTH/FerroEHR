// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The constructors of a [`Change`] a service write builds, and of the
//! [`Write`] that carries it.

use super::precondition::Expected;
use super::{Change, Write, WriteEnvelope};
use crate::ids::{AllocatedVoId, EhrId, VoId};
use crate::storage::version_repo::guarded::Guard;
use crate::storage::version_repo::stated::Stated;
use crate::versioning::Kind;
use crate::versioning::audit::AuditInput;
use crate::versioning::body::Body;
use crate::versioning::object_version_id::TreeId;
use crate::versioning::restriction;

impl Change {
    /// A [`Change::Create`] of `canonical` with the caller's envelope.
    pub(crate) fn create(
        kind: Kind,
        canonical: impl Into<Body>,
        template_id: Option<String>,
        envelope: WriteEnvelope,
    ) -> Self {
        Change::Create {
            allocated: None,
            kind,
            body: canonical.into(),
            template_id,
            signature: envelope.signature,
            lifecycle_state: envelope.lifecycle_state,
            lifecycle_text: envelope.lifecycle_text,
            attestations: envelope.attestations,
            notices: envelope.notices,
            other_input_version_uids: Vec::new(),
        }
    }

    /// A [`Change::Create`] of the party `canonical` under the id
    /// `allocated`, which other bodies of the same CONTRIBUTION may already
    /// reference.
    pub(crate) fn create_allocated(
        allocated: AllocatedVoId,
        kind: Kind,
        canonical: impl Into<Body>,
        envelope: WriteEnvelope,
    ) -> Self {
        Change::Create {
            allocated: Some(allocated),
            kind,
            body: canonical.into(),
            template_id: None,
            signature: envelope.signature,
            lifecycle_state: envelope.lifecycle_state,
            lifecycle_text: envelope.lifecycle_text,
            attestations: envelope.attestations,
            notices: envelope.notices,
            other_input_version_uids: Vec::new(),
        }
    }

    /// A [`Change::Create`] of the COMPOSITION `composition`, which a restored store
    /// lost, under the id it had.
    pub(crate) fn create_again(
        lost: AllocatedVoId,
        composition: Body,
        envelope: WriteEnvelope,
    ) -> Self {
        let template_id = composition.template_id().map(str::to_owned);
        let mut change = Self::create(Kind::Composition, composition, template_id, envelope);
        if let Change::Create { allocated, .. } = &mut change {
            *allocated = Some(lost);
        }
        change
    }

    /// A [`Change::Modify`] of `vo_id` to `canonical` with the caller's
    /// envelope; `expected` is the tip the caller's `If-Match` names.
    pub(crate) fn modify(
        vo_id: VoId,
        kind: Kind,
        canonical: impl Into<Body>,
        expected: Option<TreeId>,
        template_id: Option<String>,
        envelope: WriteEnvelope,
    ) -> Self {
        Change::Modify {
            vo_id,
            kind,
            body: canonical.into(),
            expected: expected.map(Expected::from),
            template_id,
            signature: envelope.signature,
            lifecycle_state: envelope.lifecycle_state,
            lifecycle_text: envelope.lifecycle_text,
            attestations: envelope.attestations,
            notices: envelope.notices,
            other_input_version_uids: Vec::new(),
        }
    }

    /// A [`Change::Delete`] of `vo_id`. Deletion fixes the lifecycle state at
    /// `523|deleted|` itself (master06 §Logical Deletion), so it takes no
    /// envelope lifecycle but the text a caller states beside that code
    /// ([`Self::stated`]).
    pub(crate) fn delete(vo_id: VoId, kind: Kind, expected: Option<TreeId>) -> Self {
        Change::Delete {
            vo_id,
            kind,
            expected: expected.map(Expected::from),
            signature: None,
            lifecycle_text: None,
            attestations: Vec::new(),
            other_input_version_uids: Vec::new(),
        }
    }

    /// The same change with `text` as the text its caller states beside the
    /// code of its lifecycle state.
    pub(crate) fn stated(mut self, text: Option<&Stated>) -> Self {
        match &mut self {
            Change::Create { lifecycle_text, .. }
            | Change::Modify { lifecycle_text, .. }
            | Change::Delete { lifecycle_text, .. } => *lifecycle_text = text.cloned(),
        }
        self
    }
}

impl Write {
    /// A write of `change` to the object in `ehr_id` (or an ehr-less one),
    /// reading its own commit instant and placement.
    pub(crate) fn new(ehr_id: Option<EhrId>, change: Change, audit: AuditInput) -> Self {
        Self {
            ehr_id,
            change,
            audit,
            known: restriction::Known::default(),
            placement: None,
            deleted: None,
            guard: None,
        }
    }

    /// The same write at the commit instant `now` the caller already read.
    pub(crate) fn at(self, now: jiff::Timestamp) -> Self {
        Self {
            known: restriction::Known {
                now: Some(now),
                ..self.known
            },
            ..self
        }
    }

    /// The same write off the placement the caller already read, under the
    /// per-object lock it holds or in the gate read a guard requires unchanged.
    pub(crate) fn placed(
        self,
        placement: crate::storage::version_repo::placement::Placement,
    ) -> Self {
        Self {
            placement: Some(placement),
            ..self
        }
    }

    /// The same write, committed only while what its gate read judged still
    /// holds ([`Guard`]).
    pub(crate) fn guarded(self, guard: Guard) -> Self {
        Self {
            guard: Some(guard),
            ..self
        }
    }

    /// The same write, a logical delete of a version that held `deleted`.
    pub(crate) fn deleting(
        self,
        deleted: Option<crate::system_log::categories::ContentIds>,
    ) -> Self {
        Self { deleted, ..self }
    }
}
