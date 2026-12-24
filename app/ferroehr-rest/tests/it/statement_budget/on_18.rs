// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a request costs more on `PostgreSQL` 18 than the ceilings measured on
//! 19 allow, each figure with its cause (#8080). The budgets gate on 19; on 18
//! they are reported, and a path over its figure here got worse there.
//!
//! Two things that 19 brought explain every figure:
//!
//! - **Foreign keys.** 19 checks a written row's key without a statement; 18
//!   runs `SELECT 1 FROM ONLY … FOR KEY SHARE` nested for each one
//!   (`PostgreSQL` 19 release notes §E.1.3.1.2).
//! - **`INSERT … ON CONFLICT DO SELECT`.** 18 lacks it (§E.1.3.2), so
//!   `audit.search_tokens_of` stores and reads its tokens in statements of
//!   their own (migration `audit/0012`), and a stored settings class is read
//!   after the insert that found it.
//!
//! No openEHR spec governs the statements of a request: our own design.

use super::paths::Path;

/// The nested statements a request runs on 18 beside those of 19.
#[derive(Clone, Copy, Debug)]
pub(super) struct Extra {
    /// The foreign keys checked, one statement each.
    foreign_keys: u64,
    /// The statements of `audit.search_tokens_of` beside the one it is on 19.
    search_tokens: u64,
}

impl Extra {
    /// The nested statements of both causes.
    pub(super) const fn nested(self) -> u64 {
        self.foreign_keys + self.search_tokens
    }
}

/// The statements `audit.search_tokens_of` runs on 18 beside the one of 19.
const SEARCH_TOKENS: u64 = 4;

/// `count` foreign keys checked and no search token resolved in the function.
const fn keys(count: u64) -> Extra {
    Extra {
        foreign_keys: count,
        search_tokens: 0,
    }
}

/// `count` foreign keys checked, and the search tokens of an audit record.
const fn keys_and_tokens(count: u64) -> Extra {
    Extra {
        foreign_keys: count,
        search_tokens: SEARCH_TOKENS,
    }
}

/// The extra statements of `path`, as six CI runs measured them alike.
pub(super) const fn extra(path: Path) -> Extra {
    match path {
        Path::EhrCreate => keys(6),
        Path::CommitJson
        | Path::CommitXml
        | Path::CommitFlat
        | Path::CommitStructured
        | Path::CommitContribution
        | Path::CommitContributionRepresentation
        | Path::DirectoryCreate => keys(5),
        Path::CommitUpdate => keys(4),
        Path::CommitStatus | Path::CommitDelete | Path::DirectoryUpdate | Path::DirectoryDelete => {
            keys(3)
        }
        Path::CommitParty
        | Path::CommitPartyScored
        | Path::PartyUpdate
        | Path::PartyDelete
        | Path::CommitOrganisation
        | Path::CommitGroup
        | Path::CommitRole
        | Path::CommitAgent
        | Path::CommitPartyContribution => keys_and_tokens(1),
        Path::PartyRead
        | Path::AqlParty
        | Path::TemplateRead
        | Path::TemplateExample
        | Path::QueryStore
        | Path::QueryGet
        | Path::QueryList => keys_and_tokens(0),
        _ => keys(0),
    }
}
