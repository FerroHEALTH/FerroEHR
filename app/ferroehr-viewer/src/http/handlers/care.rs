// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's care relationships: `GET /patients/{ehr_id}/care` lists the
//! subject's care relationships live on a day, or every one, each with its
//! carer's name.
//!
//! The path holds the EHR id the CDR minted, and the query the day and the
//! switch for ended relationships; the subject reference is read from the
//! record's `EHR_STATUS` on the server and never reaches the page. No carer
//! name reaches a log line.

use std::collections::BTreeMap;

use axum::extract::{Path, Query};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
use openehr_base::v1_3::base_types::identification::party_ref::PartyRef;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use openehr_rm::v1_2::ehr::ehr_status::EhrStatus;
use serde::Deserialize;
use uuid::Uuid;

use crate::cdr::care::{Span, Subject};
use crate::cdr::{Cdr, Credential};
use crate::config::Site;
use crate::http::handlers::record::header;
use crate::views::care::{Row, carer_name, object_of};
use crate::views::part::Part;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/patients/{ehr_id}/care", index);
}

/// The day and the switch the list is read with.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CareQuery {
    /// The day the relationships are live on, today when absent.
    at: Option<Date>,
    /// The ended relationships too.
    all: bool,
}

/// The subject the record's status refers to, `None` for a record with no
/// subject reference.
fn subject_of(status: &EhrStatus) -> Option<Subject> {
    let reference = status.subject.external_ref.as_deref()?;
    let id = match &reference.id {
        ObjectId::GenericId(id) => id.value.clone(),
        ObjectId::HierObjectId(id) => id.value().to_owned(),
        _ => return None,
    };
    Some(Subject {
        namespace: reference.namespace.clone(),
        id,
    })
}

/// The class and id of the party `reference` names, which a read of it
/// goes by.
fn key(reference: &PartyRef) -> (String, Option<String>) {
    (reference.r#type.clone(), object_of(reference))
}

/// The rows of `relationships` on the day `on`, each carer read once by its
/// class and id.
async fn rows(
    cdr: &Cdr,
    credential: &Credential,
    relationships: &[PartyRelationship],
    on: Date,
) -> Vec<Row> {
    let targets: BTreeMap<_, &PartyRef> = relationships
        .iter()
        .map(|relationship| (key(&relationship.target), &relationship.target))
        .collect();
    let names: BTreeMap<_, Part<String>> =
        futures::future::join_all(targets.into_iter().map(|(target, reference)| async move {
            let read = cdr.carer(credential, reference).await;
            (
                target,
                Part::of("a carer", read, |party| carer_name(&party)),
            )
        }))
        .await
        .into_iter()
        .collect();
    relationships
        .iter()
        .filter_map(|relationship| {
            let carer = names.get(&key(&relationship.target))?.clone();
            Some(Row::of(relationship, carer, on))
        })
        .collect()
}

/// `GET /patients/{ehr_id}/care`: the subject's care relationships on the
/// day the query names, with each carer's name; `None` for a record whose
/// status refers to no subject.
///
/// # Errors
/// Fails with a `404` when the CDR holds no EHR `ehr_id`.
pub async fn index(
    cdr: Inject<Cdr>,
    site: Inject<Site>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
    Query(query): Query<CareQuery>,
) -> laravel::Result<Page> {
    let (head, status) = futures::join!(
        cdr.record(&credential, ehr_id),
        cdr.ehr_status(&credential, ehr_id),
    );
    let record = header(head)?;
    let zone = TimeZone::get(&site.time_zone).unwrap_or(TimeZone::UTC);
    let on = query
        .at
        .unwrap_or_else(|| laravel::now().timestamp().to_zoned_datetime(zone).date());
    let span = Span {
        at: query.at,
        all: query.all,
    };
    let read = match status.map(|status| subject_of(&status)) {
        Ok(Some(subject)) => cdr
            .care_relationships(&credential, &subject, span)
            .await
            .map(Some),
        Ok(None) => Ok(None),
        Err(error) => Err(error),
    };
    let care = match read {
        Ok(Some(relationships)) => Part::Read {
            value: Some(rows(&cdr, &credential, &relationships, on).await),
        },
        other => Part::of("care relationships", other, |_none| None),
    };
    Ok(inertia::render(
        "Record/Care",
        props! {
            ehrId => ehr_id,
            record => record,
            care => care,
            at => on.to_string(),
            all => query.all,
            now => jiff::Timestamp::now().to_string(),
        },
    ))
}
