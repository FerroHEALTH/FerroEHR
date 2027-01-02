// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a physical deletion answers that removed nothing, or that stopped half way. No
//! openEHR spec governs it: our own design.

use crate::error::ServiceError;
use crate::error::refusal::{Clash, Refusal};
use crate::ids::EhrId;
use crate::storage::error::StorageError;
use crate::storage::moved_documents::{Moved, Stands};

/// What an erasure the database cancelled answers. It is one transaction, so sent again it
/// takes as long again.
const CANCELLED: &str = "the database cancelled the erasure, whose transaction was rolled back; \
     where it ran longer than database.statement_timeout, raise that and server.request_timeout \
     before it is sent again";

/// What an erasure `error` stopped answers: where a stored row still names what
/// was to go, which one, by its table alone. The erasure is one transaction, so
/// nothing of the record went.
///
/// NOTE: our own design; GDPR Art. 12(4) has the controller say why a request is not
/// acted on, so the operator is told, and a constraint stays in the log.
pub(super) fn held_back(error: StorageError) -> ServiceError {
    if let StorageError::Database(sqlx::Error::Database(refused)) = &error
        && refused.code().as_deref() == Some("57014")
    {
        tracing::error!("the database cancelled an erasure");
        return ServiceError::overloaded(CANCELLED, error);
    }
    let holder = match &error {
        StorageError::Database(sqlx::Error::Database(refused))
            if matches!(refused.code().as_deref(), Some("23503" | "23001")) =>
        {
            tracing::error!(
                constraint = ?refused.constraint(),
                table = ?refused.table(),
                "a stored row holds an erasure back"
            );
            refused
                .table()
                .map(|table| format!("a row of the table {table}"))
        }
        StorageError::DanglingReference(what) => {
            tracing::error!(what, "a stored row holds an erasure back");
            Some(format!(
                "a version or CONTRIBUTION that stays and names the same {what}"
            ))
        }
        _ => None,
    };
    let Some(holder) = holder else {
        return error.into();
    };
    let message = format!(
        "the erasure was rolled back and removed nothing: {holder} still refers to what it was to \
         remove; this is a fault of the server, so report it with this message"
    );
    ServiceError::Conflict(Refusal::new(Clash::State, message).with_source(error))
}

/// The `409` of an erasure of `ehr_ids`, one of which is under a restriction of processing.
pub(super) fn held_in(ehr_ids: &[EhrId]) -> ServiceError {
    let of = match ehr_ids {
        [ehr] => format!("the EHR {ehr}"),
        _ => "one of these EHRs".to_owned(),
    };
    ServiceError::conflict(format!(
        "the erasure removed nothing: the processing of {of}, or of an object in it, is \
         restricted. {LIFT}"
    ))
}

/// `error`, which stopped an erasure of many once `deleted` EHRs were erased.
pub(super) fn stopped_after(deleted: u64, error: ServiceError) -> ServiceError {
    match error {
        ServiceError::Conflict(mut refusal) if deleted > 0 => {
            let were = if deleted == 1 { "EHR was" } else { "EHRs were" };
            refusal.message = format!(
                "{deleted} {were} erased before one stopped the erasure. Of the batch it is in: {}",
                refusal.message
            );
            ServiceError::Conflict(refusal)
        }
        error => error,
    }
}

/// What the administrator does about a restriction that holds an erasure back.
pub(super) const LIFT: &str = "Decide with the person who asked for the restriction, lift it with POST \
     admin/restriction/lift, and send the erasure again";

/// The `409` of an erasure whose reach has the document `held`, which was moved from another
/// EHR, or was to be, and is there under a restriction of processing.
///
/// NOTE: GDPR Art. 18(1)(b) and (c), who asked for the restriction may need the data kept,
/// so the controller decides with them first.
pub(super) fn held_by_a_restriction(held: &Moved) -> ServiceError {
    ServiceError::conflict(format!(
        "the erasure removed nothing: it takes the content of the COMPOSITION {} out of the EHR \
         {} too, {}, and its processing is restricted there. {LIFT}",
        held.vo_id,
        held.ehr_id,
        if held.stands != Stands::Ended {
            "where it still stands because its move into this EHR stopped half way"
        } else {
            "from which it was moved into this one"
        }
    ))
}
