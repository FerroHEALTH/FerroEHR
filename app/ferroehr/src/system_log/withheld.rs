// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The person's own access trail while data is held from them.
//!
//! Regulation (EU) 2025/327 Art. 9(1) gives the person the record of every
//! access to their data, and Art. 3(3) delays their access to newly
//! registered data "until a health professional is able to properly
//! communicate and explain" it (`docs/law/eu/ehds/text.html`). A record about
//! a held composition would tell the person it exists, so the person's read
//! leaves it out through `ehds_logging::withheld` until the hold is released
//! or expires, and then serves it unchanged with its original time. The
//! syslog and FHIR feeds deliver to an Audit Record Repository (IHE ITI TF-1
//! §9.1.1.3) and the change events to the deployment's broker, none of which
//! is the access service Art. 9(2) names, so they carry such records
//! unfiltered. No openEHR spec governs it: our own design/extension.

use ehds_logging::detail;
use ehds_logging::withheld::{Holds, Reader};
use jiff::Timestamp;
use openehr_its::rest::stored_query::QualifiedQueryName;
use sea_query::{Alias, Expr, ExprTrait, PostgresQueryBuilder, Query};
use sea_query_sqlx::{SqlxBinder as _, SqlxValues};

use crate::db::acquire::acquire;
use crate::db::unkept;
use crate::ids::VoId;
use crate::service::linkage::cohort::COHORT;
use crate::system_log::AuditError;
use crate::system_log::event::{AuditEvent, ObjectClass};
use crate::system_log::fhir::{access_record, to_resource};
use crate::system_log::message::AuditContext;
use crate::system_log::render::classified;
use crate::system_log::search::condition::search_condition;
use crate::system_log::search::{TokenMatch, resolve_criteria};
use crate::system_log::store::page_shapes::Kind;
use crate::system_log::store::record_read::RecordId;
use crate::system_log::store::{
    AuditCriterion, AuditPage, AuditSearchFilter, AuditStore, TrailReader, newest_first,
};

impl AuditStore {
    /// The EHR ids the records `filter` selects name, each once.
    ///
    /// # Errors
    /// [`AuditError::Store`] when a query fails.
    pub async fn ehrs_of(&self, filter: &AuditSearchFilter) -> Result<Vec<String>, AuditError> {
        let Some(resolved) = resolve_criteria(&self.pool, filter).await? else {
            return Ok(Vec::new());
        };
        let (template, values) = self.shaped(Kind::Ehrs, filter, &resolved);
        let rows = unkept::rows(
            &mut *acquire(&self.pool).await?,
            sqlx::AssertSqlSafe(template.sql(0)),
            values,
        )
        .await?;
        Ok(rows
            .iter()
            .map(|row| sqlx::Row::try_get(row, 0))
            .collect::<Result<_, sqlx::Error>>()?)
    }

    /// The ITI-81 retrieval of the person's own trail: the records `filter`
    /// selects that [`Holds::trail`] shows the person at `now`, newest first,
    /// and how many there are when the filter asks.
    ///
    /// Every matching record is read to count what the person sees, so the
    /// total and the pages agree; the service takes this path only while a
    /// hold of the person is in force.
    ///
    /// # Errors
    /// [`AuditError::Store`] when a query fails, and the rendering errors of a
    /// record that cannot be read back.
    pub async fn search_for_person(
        &self,
        filter: &AuditSearchFilter,
        holds: &Holds,
        now: Timestamp,
    ) -> Result<AuditPage, AuditError> {
        let Some(resolved) = resolve_criteria(&self.pool, filter).await? else {
            return Ok(AuditPage::empty(filter));
        };
        let (template, values) = self.shaped(Kind::Trail, filter, &resolved);
        let rows = unkept::rows(
            &mut *acquire(&self.pool).await?,
            sqlx::AssertSqlSafe(template.sql(0)),
            values,
        )
        .await?;
        let skip = usize::try_from(Ord::max(filter.offset, 0)).unwrap_or(usize::MAX);
        let take = usize::try_from(filter.count.clamp(1, 1000)).unwrap_or(50);
        let mut shown = 0_usize;
        let mut documents = Vec::new();
        for row in &rows {
            let (policy, stored) = self.record_of(row).await?;
            let (mut event, subject) = classified(stored, &policy.categories)?;
            if !shows(holds, &event, &policy.context, subject.as_deref(), now)? {
                continue;
            }
            if shown >= skip && documents.len() < take {
                let delayed = filter.reader == TrailReader::DelayedPerson;
                let named = delayed.then(|| leave_grounds_out(&mut event));
                let mut document =
                    to_resource(&event, &policy.context, subject.as_deref())?.into_resource();
                if let Some(named) = named {
                    leave_summaries_out(&mut document, named);
                }
                document.id = Some(RecordId::of_row(row)?.into());
                documents.push(document);
            }
            shown = shown.saturating_add(1);
        }
        let more = shown > skip.saturating_add(documents.len());
        Ok(AuditPage {
            total: filter
                .total
                .then(|| i64::try_from(shown).unwrap_or(i64::MAX)),
            documents,
            more,
        })
    }
}

/// The entity of an access record that holds what it reached, as `ehds-logging`
/// names it.
const CATEGORIES: &str = "ehds-categories";
/// The entity of an access record that holds one origin of what it reached.
const ORIGIN: &str = "origin";
/// What of [`CATEGORIES`] says nothing of the objects: the correlation and the
/// regulatory facts.
const NO_SUMMARY: [&str; 6] = [
    detail::CORRELATION,
    detail::CORRELATION_SOURCE,
    detail::LEGAL_BASIS,
    detail::LEGAL_CONDITION,
    detail::CONTROLLER,
    detail::PROCESSOR,
];

/// The filter `filter` reads the trail of a person by whose access the deployment may
/// delay (EHDS Art. 3(3), `docs/law/eu/ehds/text.html`), or `None` when it then
/// matches no record.
///
/// The name of a stored query is left out of what they read
/// ([`leave_grounds_out`]), so no record is found by one either. No openEHR spec
/// governs it: our own design.
pub(crate) fn of_delayed_person(filter: &AuditSearchFilter) -> Option<AuditSearchFilter> {
    let mut filter = AuditSearchFilter {
        reader: TrailReader::DelayedPerson,
        ..filter.clone()
    };
    for criterion in &mut filter.criteria {
        if let AuditCriterion::Entity(values) = criterion {
            values.retain(|value| !names_query(value));
            if values.is_empty() {
                return None;
            }
        }
    }
    Some(filter)
}

/// Whether the resource id `id` is the name of a stored query or of a cohort, as the
/// record of a query keeps it, and not the id of an object.
pub(crate) fn names_query(id: &str) -> bool {
    // NOTE: the record keeps the path segment as sent, so a name may stand percent-encoded.
    let Ok(name) = urlencoding::decode(id) else {
        return false;
    };
    name.starts_with(COHORT)
        || (name.parse::<QualifiedQueryName>().is_ok() && VoId::from_uid_head(&name).is_err())
}

/// Leaves out of `event` which query it ran, when it records one, and, unless it names
/// its objects, the grounds the access decision gave it; whether it names them, as
/// [`leave_summaries_out`] then takes it.
///
/// The rendering of a query with categories then names the operation, and one without
/// them names nothing. A directive or rule an emergency lifted is a ground where its
/// data was reached, so it tells of what kind the data is.
pub(crate) fn leave_grounds_out(event: &mut AuditEvent) -> bool {
    if event.object == ObjectClass::Query {
        event.object_id = None;
    }
    let named = crate::access_log::entry::names_objects(event);
    if !named && let Some(decided) = &mut event.decided {
        decided.grounds.clear();
        decided.policies.clear();
    }
    named
}

/// Leaves out of `document` how many rows or objects its access answered, and,
/// unless the record names its objects (`named`), its categories, origins and
/// period, which sum up all of them, and the reason its accessor stated, the text of
/// a purpose. The purposes and the mark of an emergency stay.
///
/// A person whose access the deployment may delay (EHDS Art. 3(3),
/// `docs/law/eu/ehds/text.html`) reads every record so, whether or not a
/// document is held at the time. No openEHR spec governs it: our own design.
pub(crate) fn leave_summaries_out(
    document: &mut fhir_types::r4::audit_event::AuditEvent,
    named: bool,
) {
    document.entity.retain_mut(|entity| {
        let name = entity.name.as_ref().and_then(|name| name.value.as_deref());
        if name == Some(ORIGIN) {
            return named;
        }
        if name == Some(CATEGORIES) {
            if !named {
                entity.security_label.clear();
            }
            entity.detail.retain(|held| {
                let kind = held.r#type.value.as_deref().unwrap_or_default();
                kind != detail::DELIVERED && (named || NO_SUMMARY.contains(&kind))
            });
        }
        true
    });
    if !named {
        let of_agents = document.agent.iter_mut();
        let purposes = of_agents.flat_map(|agent| &mut agent.purpose_of_use);
        for purpose in purposes.chain(&mut document.purpose_of_event) {
            purpose.text = None;
        }
    }
}

/// The read of the EHR ids the records `filter` selects name, each once, its
/// token criteria resolved to `resolved`.
pub(crate) fn ehrs_statement(
    filter: &AuditSearchFilter,
    resolved: &[Option<TokenMatch>],
) -> (String, SqlxValues) {
    Query::select()
        .distinct()
        .column(Alias::new("ehr_id"))
        .from((Alias::new("audit"), Alias::new("audit_record")))
        .cond_where(search_condition(filter, resolved))
        .and_where(Expr::col(Alias::new("ehr_id")).is_not_null())
        .build_sqlx(PostgresQueryBuilder)
}

/// The read of the records `filter` selects, newest first, its token
/// criteria resolved to `resolved`.
pub(crate) fn trail_statement(
    filter: &AuditSearchFilter,
    resolved: &[Option<TokenMatch>],
) -> (String, SqlxValues) {
    newest_first(search_condition(filter, resolved)).build_sqlx(PostgresQueryBuilder)
}

/// Whether the person sees the record of `event` at `now`.
///
/// # Errors
/// [`AuditError::Render`] when the record has no form as an access record.
fn shows(
    holds: &Holds,
    event: &AuditEvent,
    ctx: &AuditContext,
    subject: Option<&str>,
    now: Timestamp,
) -> Result<bool, AuditError> {
    Ok(match access_record(event, ctx, subject)? {
        Some(record) => holds.shows(Reader::Person, &record, now),
        // NOTE: EHDS Art. 3(3), a record outside the access record (a hold's own mark) names
        // only its object, which the register holds by the same key.
        None => event
            .object_id
            .as_deref()
            .is_none_or(|object| !holds.withholds(object, now)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access_log::projection::tests::policy;
    use crate::system_log::event::{EventActionCode, EventOutcome};

    /// A stored query whose name says what it looks for.
    const SCREENING: &str = "org.example::hiv_screening";
    /// A versioned object.
    const OBJECT: &str = "7d44b88c-4199-4bad-97dc-d78268e01398";

    #[test]
    fn a_name_is_told_from_the_id_of_an_object() {
        for name in [
            SCREENING,
            "org.example%3A%3Ahiv_screening",
            "hiv_screening",
            "cohort:0a1b",
        ] {
            assert!(names_query(name), "{name}");
        }
        let version = format!("{OBJECT}::example.cdr::1");
        for id in [OBJECT, &version, "audit-log:patient-7", "access-delay:7d44"] {
            assert!(!names_query(id), "{id}");
        }
    }

    #[test]
    fn a_delayed_person_searches_by_the_id_of_an_object_alone() {
        let entity = |values: &[&str]| AuditSearchFilter {
            criteria: vec![AuditCriterion::Entity(
                values.iter().map(|value| (*value).to_owned()).collect(),
            )],
            ..AuditSearchFilter::default()
        };
        assert!(of_delayed_person(&entity(&[SCREENING])).is_none());
        let filter = of_delayed_person(&entity(&[SCREENING, OBJECT])).expect("an object is left");
        assert_eq!(filter.reader, TrailReader::DelayedPerson);
        assert_eq!(filter.criteria, entity(&[OBJECT]).criteria);
    }

    /// The record of a stored query names its operation in the place of the query, or no
    /// query where the access has no categories, and that of any other access keeps its object.
    #[test]
    fn a_record_without_its_query_is_rendered_by_its_operation() {
        use crate::system_log::categories::{AccessedContent, QueryConstraints};
        use base64::Engine as _;
        use base64::engine::general_purpose::STANDARD;
        let policy = policy();
        let rendered = |event: &AuditEvent| {
            let resource = to_resource(event, &policy.context, Some("patient-7")).expect("renders");
            crate::system_log::fhir::value_of(&resource)
                .expect("a JSON form")
                .to_string()
        };
        let mut event = AuditEvent::new(
            EventActionCode::Execute,
            ObjectClass::Query,
            EventOutcome::Success,
        );
        event.event_type = Some(crate::system_log::event::EventType::rest(
            "query_execute_stored_query",
        ));
        event.object_id = Some(SCREENING.to_owned());
        let content = AccessedContent::Query(QueryConstraints::default());
        for (category, instead) in [
            (
                Some(policy.categories.classify(&content, false)),
                "query_execute_stored_query",
            ),
            (None, "UNKNOWN"),
        ] {
            let mut event = event.clone();
            event.category = category;
            assert!(rendered(&event).contains(&STANDARD.encode(SCREENING)));
            assert!(!leave_grounds_out(&mut event), "a query names no document");
            let shown = rendered(&event);
            assert!(!shown.contains(&STANDARD.encode(SCREENING)), "{shown}");
            assert!(!shown.contains(SCREENING), "{shown}");
            assert!(shown.contains(&STANDARD.encode(instead)), "{shown}");
        }

        let mut read = AuditEvent::new(
            EventActionCode::Read,
            ObjectClass::Composition,
            EventOutcome::Success,
        );
        read.object_id = Some(OBJECT.to_owned());
        assert!(leave_grounds_out(&mut read), "the read names its document");
        assert_eq!(read.object_id.as_deref(), Some(OBJECT));
    }

    /// The clinician's words and the policies of the grounds are in the record of a named
    /// document alone; the purpose and the mark of the emergency are in every record.
    #[test]
    fn a_record_that_names_no_document_shows_no_ground() {
        use crate::access_eval::justification::{Justification, Reason};
        use crate::access_eval::record::Decision;
        use crate::system_log::categories::AccessedContent;
        const REASON: &str = "To see the new biopsy";
        const POLICY: &str = "2c3d4e5f-6a7b-4c8d-9e0f-a1b2c3d4e5f7::example.cdr::1";
        let policy = policy();
        let category = policy
            .categories
            .classify(&AccessedContent::Objects(Vec::new()), false);
        for (object, named, category) in [
            (ObjectClass::Composition, true, Some(&category)),
            (ObjectClass::Contribution, false, Some(&category)),
            (ObjectClass::Extract, false, Some(&category)),
            (ObjectClass::Query, false, Some(&category)),
            (ObjectClass::Composition, true, None),
            (ObjectClass::Contribution, false, None),
            (ObjectClass::Extract, false, None),
            (ObjectClass::Query, false, None),
        ] {
            let mut event = AuditEvent::new(EventActionCode::Read, object, EventOutcome::Success);
            event.object_id = Some(OBJECT.to_owned());
            event.user_id = "alice".to_owned();
            event.category = category.cloned();
            event.purpose = Some("ETREAT".to_owned());
            event.justification = Some(Box::new(Justification {
                emergency: true,
                reason: Reason::new(REASON).expect("a reason"),
            }));
            event.decided = Some(Box::new(Decision {
                policies: vec![POLICY.to_owned()],
                ..Decision::default()
            }));
            let rendered = |event: &AuditEvent| {
                to_resource(event, &policy.context, Some("patient-7"))
                    .expect("renders")
                    .into_resource()
            };
            let text = |document: &fhir_types::r4::audit_event::AuditEvent| {
                serde_json::to_string(document).expect("a JSON form")
            };
            let whole = text(&rendered(&event));
            assert!(whole.contains(REASON) && whole.contains(POLICY), "{whole}");
            assert_eq!(leave_grounds_out(&mut event), named, "{object:?}");
            let mut document = rendered(&event);
            leave_summaries_out(&mut document, named);
            let shown = text(&document);
            assert_eq!(shown.contains(REASON), named, "{object:?}: {shown}");
            assert_eq!(shown.contains(POLICY), named, "{object:?}: {shown}");
            assert!(shown.contains("ETREAT"), "{object:?}: {shown}");
        }
    }
}
