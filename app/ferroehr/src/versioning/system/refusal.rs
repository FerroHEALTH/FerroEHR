// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the refusals of a system's commit say.

use std::collections::BTreeSet;

use super::{issuer_of, names_device};
use crate::error::{ServiceError, Violation};
use crate::versioning::content_facts::{Identifier, names_person};

/// The refusal of a client of the origin `person` alone that writes `what`, which is
/// no document: a person inserts documents (EHDS Art. 5).
pub(super) fn beyond_documents(what: &str) -> ServiceError {
    ServiceError::not_permitted(format!(
        "a commit_composition grant whose origin is person admits COMPOSITIONs alone (EHDS \
         Art. 5); a system client writes {what} only when a grant of it has the origin relay \
         or device"
    ))
}

/// How many issuers a refusal repeats.
const ISSUERS_TOLD: usize = 3;

/// How many characters of an issuer a refusal repeats.
const ISSUER_CHARS: usize = 100;

/// The refusal of a relayed person act whose composer and performers carry the
/// identifiers `acting` and name no professional, with why each does not count.
pub(super) fn names_nobody(acting: &[Identifier<'_>]) -> ServiceError {
    let mut detail = "a relayed person act names the professional by an identifier with its \
                      issuer, in the composer or in the performer of a participation (EHDS \
                      Art. 13(4))"
        .to_owned();
    if acting.iter().any(names_device) {
        detail.push_str("; an identifier of the type device names a system");
    }
    if acting.iter().any(names_person) {
        detail
            .push_str("; an identifier of the type Patient or RelatedPerson names no professional");
    }
    let is_another =
        |identifier: &&Identifier<'_>| !names_device(identifier) && !names_person(identifier);
    let mut people = acting.iter().filter(is_another);
    if people.any(|identifier| issuer_of(identifier).is_none()) {
        detail.push_str("; an identifier without an issuer names nobody");
    }
    let unlisted: BTreeSet<&str> = acting
        .iter()
        .filter(is_another)
        .filter_map(issuer_of)
        .collect();
    if !unlisted.is_empty() {
        let told: Vec<String> = unlisted
            .iter()
            .take(ISSUERS_TOLD)
            .map(|issuer| issuer.chars().take(ISSUER_CHARS).collect())
            .collect();
        detail.push_str("; no relay grant of the client lists the issuer ");
        detail.push_str(&told.join(", "));
        if unlisted.len() > ISSUERS_TOLD {
            detail.push_str(" or another it names");
        }
        detail.push_str(" as a professional_identifier_issuer");
    }
    ServiceError::content_invalid(Violation::new(detail).with_path("COMPOSITION.composer"))
}
