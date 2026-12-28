// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The version of a party or a relationship the protection rules judge, whether
//! a commit wrote it or an import is about to.

use crate::ids::VoId;
use crate::versioning::Kind;
use crate::versioning::change::Committed;

/// The version of a party or a relationship the rules judge: its object, its
/// kind and its commit ordinal.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Judged {
    /// The object's kind.
    pub(crate) kind: Kind,
    /// The object.
    pub(crate) vo_id: VoId,
    /// The version's commit ordinal in the object.
    pub(crate) sys_version: i32,
}

impl From<&Committed> for Judged {
    fn from(committed: &Committed) -> Self {
        Self {
            kind: committed.kind,
            vo_id: committed.vo_id,
            sys_version: committed.sys_version,
        }
    }
}
