// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The rules a write by the record's person meets (EHDS Art. 5).
//!
//! Regulation (EU) 2025/327 Art. 5 lets a natural person or their
//! representative insert information in their own EHR; it "shall be clearly
//! distinguishable as having been inserted by the natural person or by his or
//! her representative", and they "shall not be able to directly alter the
//! electronic health data and related information inserted by health
//! professionals" (`docs/law/eu/ehds/text.html` Art. 5). The marker is the
//! committer `PARTY_SELF` of the person or the `PARTY_RELATED` of their
//! representative ([`crate::versioning::committer::resolve`]); these are the
//! refusals. No openEHR spec governs who may change what: our own design.

use crate::versioning::body::Body;
use openehr_base::prelude::ObjectVersionId;
use sqlx::PgConnection;

use crate::error::ServiceError;
use crate::ids::VoId;
use crate::versioning::Kind;
use crate::versioning::change::Preceding;
use crate::versioning::object_version_id::components;

/// Refuses a COMPOSITION a person commits whose composer is someone else.
///
/// The composer is "the person primarily responsible for the content of the
/// Composition", and "when it is the patient, the special self instance of
/// `PARTY_PROXY` will be used" (RM `UML/classes/org.openehr.rm.composition.composition.adoc`);
/// `PARTY_RELATED` is used "whenever the relationship of the party to the record
/// subject is required" (RM common master04 §Referring to Demographic Entities),
/// which is how a representative (EHDS Art. 4(2)) is named. Refusing every other composer keeps a person from presenting what
/// they insert as a professional's (EHDS Art. 5); our own design, as no openEHR
/// spec governs it.
///
/// # Errors
/// [`ServiceError::Restricted`] (`403`) when a person commits a COMPOSITION
/// whose composer is neither `PARTY_SELF` nor `PARTY_RELATED`.
pub(crate) fn refuse_composing_for_others(kind: Kind, body: &Body) -> Result<(), ServiceError> {
    if kind != Kind::Composition || !crate::versioning::committer::inserts_for_the_person() {
        return Ok(());
    }
    let composer = body.content_facts().composer_type;
    match composer {
        Some("PARTY_SELF" | "PARTY_RELATED") => Ok(()),
        _ => Err(ServiceError::not_permitted(
            "a COMPOSITION a person inserts in their own EHR names the person (PARTY_SELF) \
             or their representative (PARTY_RELATED) as its composer (EHDS Art. 5)",
        )),
    }
}

/// Refuses a person's change to a version the person did not insert.
///
/// A person or their representative "shall not be able to directly alter the
/// electronic health data and related information inserted by health
/// professionals" (EHDS Art. 5, `docs/law/eu/ehds/text.html`). The person
/// inserted a version whose committer is `PARTY_SELF` (RM common master04
/// §Audit Details) or `PARTY_RELATED`, or a demographic version whose
/// committer names their `PERSON`: our own design. An `EHR_ACCESS` is no
/// health data; [`crate::service::ehr::access_rule`] decides who changes it.
///
/// # Errors
/// [`ServiceError::Restricted`] (`403`) when a person or their representative
/// changes a version whose committer is neither `PARTY_SELF` nor
/// `PARTY_RELATED`; the storage error of the committer read.
pub(super) async fn refuse_altering_others(
    tx: &mut PgConnection,
    kind: Kind,
    vo_id: VoId,
    preceding: &Preceding,
) -> Result<(), ServiceError> {
    // NOTE: EHDS Art. 5 and Art. 8, an EHR_ACCESS holds the person's own access
    // choices, whose writers the gate-keeper rule decides (service::ehr::access_rule).
    if kind == Kind::EhrAccess || !crate::versioning::committer::inserts_for_the_person() {
        return Ok(());
    }
    let (committer, named) =
        crate::storage::version_repo::placement::committer_of(tx, vo_id, preceding.sys_version)
            .await?
            .unwrap_or_default();
    let inserted = if kind.is_demographic() {
        let patient = crate::party_binding::protect::patient_person().map(|p| p.to_string());
        named.is_some() && named == patient
    } else {
        marks_the_person(committer.as_deref())
    };
    if inserted {
        return Ok(());
    }
    Err(ServiceError::not_permitted(format!(
        "version {} of {} {vo_id} was not inserted by the person, who may not \
         alter data a health professional inserted (EHDS Art. 5)",
        preceding.tree,
        kind.as_str()
    )))
}

/// Whether a committer of the `PARTY_PROXY` class `committer` is the record's
/// person or their representative.
fn marks_the_person(committer: Option<&str>) -> bool {
    matches!(committer, Some("PARTY_SELF" | "PARTY_RELATED"))
}

/// Refuses a person's change to the item tags of a version the person did not
/// insert: `version`, or the latest for the tags of the whole object.
///
/// An `ITEM_TAG` is information related to its target (EHDS Art. 5,
/// `docs/law/eu/ehds/text.html`) and names no author (RM common
/// `UML/classes/org.openehr.rm.common.item_tag.adoc`), so a person's beside it would
/// not be "clearly distinguishable", and a `PUT` replaces the whole list. No openEHR spec governs who may tag what: our own design.
///
/// # Errors
/// [`ServiceError::Restricted`] (`403`) when a person or their representative
/// tags a version whose committer is neither; the storage error of the committer
/// read, which runs for such a caller alone.
pub(crate) async fn refuse_tagging_others(
    pool: &sqlx::PgPool,
    vo_id: VoId,
    version: Option<&ObjectVersionId>,
) -> Result<(), ServiceError> {
    if !crate::versioning::committer::inserts_for_the_person() {
        return Ok(());
    }
    let system = version.map(ObjectVersionId::creating_system_id_str);
    let tree = match version {
        Some(version) => components(version)?.1.columns(),
        None => (0, 0, 0),
    };
    let mut conn = crate::db::acquire::acquire(pool).await?;
    let committer =
        crate::storage::version_repo::placement::committer_at(&mut conn, vo_id, system, tree)
            .await?;
    if marks_the_person(committer.as_deref()) {
        return Ok(());
    }
    Err(ServiceError::not_permitted(format!(
        "versioned object {vo_id} was not inserted by the person, who may not change the \
         item tags of what a health professional inserted (EHDS Art. 5)"
    )))
}
