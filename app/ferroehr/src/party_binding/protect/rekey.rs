// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The one change of a present binding key the protection lets through: the
//! re-key an administrator or the operator asked for. No openEHR spec governs
//! the binding: our own design.

use tokio::task_local;
use uuid::Uuid;

task_local! {
    /// The key change the running re-key may make.
    pub(super) static REKEY: Rekey;
}

/// One key change an administrator re-key makes: on the `PERSON` `party`,
/// the key `from` (absent when it binds a key for the first time) becomes
/// `to`.
#[derive(Clone, PartialEq, Eq)]
pub struct Rekey {
    /// The `PERSON`'s container.
    pub party: Uuid,
    /// The canonical key `(issuer, value)` the re-key retires.
    pub from: Option<(String, String)>,
    /// The canonical key `(issuer, value)` the re-key binds.
    pub to: (String, String),
}

impl std::fmt::Debug for Rekey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rekey")
            .field("party", &self.party)
            .field("issuer", &self.to.0)
            .finish_non_exhaustive()
    }
}

/// Runs `fut` as the administrator re-key `change`: a commit inside it may
/// change that one `PERSON`'s binding key from `change.from` to `change.to`.
pub fn rekey<F: Future>(change: Rekey, fut: F) -> impl Future<Output = F::Output> {
    REKEY.scope(change, fut)
}
