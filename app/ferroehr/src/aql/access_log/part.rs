// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The stored parts of an access-log entry a path is read in. No openEHR spec
//! governs the storage: our own design.

/// The stored part of an entry a path is read in (`Part::of`).
#[derive(Debug, Clone, Copy)]
pub(super) enum Part {
    /// The record as one document, `audit.access_log_document`.
    Document,
    /// The row part with the members its index columns give back.
    Restored,
    /// The shared part.
    Shared,
    /// The row part as stored.
    Row,
}

macro_rules! document {
    () => {
        "CASE WHEN r.member_group IS NULL \
              THEN audit.access_log_document(r.content, r.shared_content, r.record_type, \
                   r.uid, r.time_recorded, r.ehr_id, r.request_id, r.resource_id) \
              ELSE audit.access_log_party_document(audit.access_log_member_document( \
                   audit.access_log_document(r.content, r.shared_content, r.record_type, \
                   r.uid, r.time_recorded, r.ehr_id, r.request_id, r.resource_id), \
                   r.member_subject, r.member_namespace, r.member_failed, r.member_count, \
                   r.member_categories), r.member_class, r.resource_id) END"
    };
}

macro_rules! row_part {
    () => {
        "audit.access_log_row_part(r.content::jsonb, r.request_id, r.resource_id)"
    };
}

macro_rules! shared {
    () => {
        "r.shared_content::jsonb"
    };
}

macro_rules! row {
    () => {
        "r.content::jsonb"
    };
}

impl Part {
    /// The stored part that holds the top-level member `first` of an entry's
    /// canonical form: the shared part for a member only it keeps, the row
    /// part for one only the row keeps, and the record as one document for a
    /// member both parts or the columns hold, `items` (whose only item's
    /// categories the shared part keeps, #6322), `outcome`, `query`, the
    /// access details, `_type`, `uid`, `time_recorded` and `ehr_id`, and the
    /// row part with the members its index columns give back for `channel`
    /// (#6005).
    pub(super) fn of(first: Option<&str>) -> Self {
        match first {
            Some(name) if crate::access_log::stored_form::SHARED.contains(&name) => Self::Shared,
            Some("channel") => Self::Restored,
            Some(
                "items" | "outcome" | "query" | "other_details" | "_type" | "uid" | "time_recorded"
                | "ehr_id",
            )
            | None => Self::Document,
            Some(_) => Self::Row,
        }
    }

    /// The SQL of this part.
    pub(super) fn sql(self) -> &'static str {
        match self {
            Self::Document => document!(),
            Self::Restored => row_part!(),
            Self::Shared => shared!(),
            Self::Row => row!(),
        }
    }
}
