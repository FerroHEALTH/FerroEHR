// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which entries of a record's access log its representative is shown.
//!
//! A representative reads the log for the person (EHDS Art. 4(2) and 9(1)) and
//! the directives of the record bind them in it as in every other read
//! (Art. 8, `docs/law/eu/ehds/text.html`). An entry is shown when each object
//! it names is one the request may read. One that names an object the store no
//! longer holds, or the record's `EHR_ACCESS`, is left out, and so is an access
//! that was not granted and names no object, since the answer to such an access
//! never says why. The person's own log and a reviewer's lose nothing here. No
//! openEHR spec governs the access log: our own design.

use std::collections::{BTreeMap, BTreeSet};

use ehds_logging::withheld::Holds;
use jiff::Timestamp;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
use openehr_base::v1_3::base_types::identification::object_ref::ObjectRef;
use openehr_rm::draft::access_control::terminology::Term as _;
use openehr_rm::draft::access_control::terminology::log::Outcome;
use openehr_rm::draft::access_log::access_log::access_log_entry::AccessLogEntry;
use openehr_rm::draft::access_log::access_log::accessed_item::AccessedItem;
use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::service::admin::{access_repair, marks};
use crate::service::ehr::opt_out_override::OPT_OUT_OVERRIDE;
use crate::storage::access_facts::{
    HeadFacts, RefusedVersions, judges_each_version, of_contributions, of_objects, refused_versions,
};
use crate::storage::version_repo::ehr_access::settings_objects;

/// The registers whose acts change or lift the record's access settings.
const SETTINGS: [&str; 3] = [
    access_repair::ACT,
    access_repair::SETTINGS,
    OPT_OUT_OVERRIDE,
];

/// What one item of an entry names.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Named {
    /// The record itself, or something that is no object of a record.
    NoObject,
    /// A versioned object, and the rest of the version's id when it names one.
    Object(VoId, Option<String>),
    /// A CONTRIBUTION.
    Contribution(Uuid),
    /// The record's access settings.
    Settings,
    /// An id this store gives to nothing.
    Unknown,
}

/// The objects and CONTRIBUTIONs of some records that the running request may
/// read, the records' access settings not among them.
#[derive(Debug, Default)]
pub(super) struct Readable {
    objects: BTreeSet<VoId>,
    refused: RefusedVersions,
    contributions: BTreeSet<Uuid>,
}

impl Readable {
    /// Whether a representative is shown `entry`.
    pub(super) fn shows(&self, entry: &AccessLogEntry) -> bool {
        let named = named(entry);
        let granted = Outcome::read_coded(&entry.outcome.result).ok() == Some(Outcome::Granted);
        let objects = named.iter().any(|named| *named != Named::NoObject);
        (granted || objects)
            && named.iter().all(|named| match named {
                Named::NoObject => true,
                Named::Object(vo_id, version) => {
                    self.objects.contains(vo_id)
                        && version
                            .as_deref()
                            .is_none_or(|tail| !self.refused.named(*vo_id, tail))
                }
                Named::Contribution(id) => self.contributions.contains(id),
                Named::Settings | Named::Unknown => false,
            })
    }
}

impl FerroEhrService {
    /// What of the objects `entries` name, of the records `ehrs`, the running
    /// request may read, in one statement per kind of thing whatever the
    /// number of entries. A CONTRIBUTION is read when one of its objects is, and
    /// none that `holds` withholds from the person at `now` (EHDS Art. 3(3)) is.
    ///
    /// # Errors
    /// As [`Self::ehr_verdict`], and the storage faults of the reads.
    pub(super) async fn readable_of_log(
        &self,
        (ehrs, holds, now): (&[EhrId], Option<&Holds>, Timestamp),
        entries: impl Iterator<Item = &AccessLogEntry> + Send,
    ) -> Result<Readable, ServiceError> {
        let mut objects = BTreeSet::new();
        let mut versioned = BTreeSet::new();
        let mut contributions = BTreeSet::new();
        for named in entries.flat_map(named) {
            match named {
                Named::Object(vo_id, version) => {
                    objects.insert(vo_id);
                    if version.is_some() {
                        versioned.insert(vo_id);
                    }
                }
                Named::Contribution(id) => {
                    contributions.insert(id);
                }
                Named::NoObject | Named::Settings | Named::Unknown => {}
            }
        }
        // NOTE: our own design, the statements run whatever the entries name, so the time of an
        // answer does not tell an entry that is left out from none.
        self.judge_request_ehrs(ehrs).await?;
        let mut conn = acquire(&self.pool).await?;
        let settings = settings_objects(&mut conn, ehrs).await?;
        let reads = |facts: &HeadFacts| {
            facts.ehr_id.is_some_and(|ehr_id| ehrs.contains(&ehr_id))
                && !settings.contains(&facts.vo_id)
                && facts.admitted()
        };
        let objects: Vec<VoId> = objects.into_iter().collect();
        let mut readable = Readable {
            objects: of_objects(&mut conn, &objects)
                .await?
                .iter()
                .filter(|facts| reads(facts))
                .map(|facts| facts.vo_id)
                .collect(),
            ..Readable::default()
        };
        if ehrs.iter().any(|ehr_id| judges_each_version(Some(*ehr_id))) {
            versioned.retain(|vo_id| readable.objects.contains(vo_id));
            if !versioned.is_empty() {
                let versioned: Vec<VoId> = versioned.into_iter().collect();
                readable.refused = refused_versions(&mut conn, &versioned).await?;
            }
        }
        let contributions: Vec<Uuid> = contributions.into_iter().collect();
        // A version is read when what it states and what the latest one states both admit it.
        let mut members: BTreeMap<(Uuid, VoId), bool> = BTreeMap::new();
        for (id, facts) in of_contributions(&mut conn, &contributions).await? {
            *members.entry((id, facts.vo_id)).or_insert(true) &= reads(&facts)
                && !holds.is_some_and(|holds| holds.withholds(&facts.vo_id.to_string(), now));
        }
        readable.contributions = members
            .into_iter()
            .filter_map(|((id, _), read)| read.then_some(id))
            .collect();
        Ok(readable)
    }
}

/// What the items of `entry` name.
fn named(entry: &AccessLogEntry) -> Vec<Named> {
    let ehr = entry.ehr_id.as_ref().map(HierObjectId::value);
    entry
        .items
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|item| named_by(item, ehr))
        .collect()
}

/// What `item` of an entry about the record `ehr` names.
fn named_by(item: &AccessedItem, ehr: Option<&str>) -> Named {
    if let Some(version) = &item.version_id {
        let (object, tail) = version.value().split_once("::").unwrap_or_default();
        return object.parse().map_or(Named::Unknown, |object| {
            Named::Object(VoId(object), Some(tail.to_owned()))
        });
    }
    let Some(ObjectRef::ObjectRef(object)) = &item.object else {
        return Named::NoObject;
    };
    let id = match &object.id {
        ObjectId::HierObjectId(id) => id.value(),
        ObjectId::GenericId(id) => id.value.as_str(),
        _ => return Named::Unknown,
    };
    match object.r#type.as_str() {
        "CONTRIBUTION" => id.parse().map_or(Named::Unknown, Named::Contribution),
        "EHR" | "COMPOSITION" | "FOLDER" => {
            let (register, id) = id.rsplit_once(':').unwrap_or(("", id));
            if SETTINGS.contains(&register) {
                Named::Settings
            } else if Some(id) == ehr || id == marks::EHR_WIDE {
                Named::NoObject
            } else {
                id.parse()
                    .map_or(Named::Unknown, |id| Named::Object(VoId(id), None))
            }
        }
        // NOTE: our own design, the log itself, an extract and a party are no object of a record.
        _ => Named::NoObject,
    }
}

#[cfg(test)]
mod tests {
    use openehr_rm::draft::access_control::terminology::Term;
    use serde_json::json;

    use super::*;

    const EHR: &str = "7d44b88c-4199-4bad-97dc-d78268e01398";
    const OBJECT: &str = "0b2c5f1e-8d4a-4c6b-9e7f-3a1d2c4b5e6f";

    /// The shared fixture's entry about [`EHR`], with `result` and one item, a
    /// local reference to `id` of class `class`.
    fn entry(result: Outcome, class: &str, id: &str) -> AccessLogEntry {
        let mut entry: AccessLogEntry = serde_json::from_str(include_str!(
            "../../../../../crates/openehr-rm/tests/fixtures/draft/access_log_entry.json"
        ))
        .expect("the fixture reads");
        entry.ehr_id = Some(HierObjectId::new(EHR).expect("an EHR id"));
        entry.outcome.result = Term::coded(result);
        let item = crate::access_log::entry::read_item(class, id, true);
        entry.items = serde_json::from_value(json!([item])).expect("one item");
        entry
    }

    /// An entry that names no object of the record is shown when it was granted.
    #[test]
    fn an_access_to_the_record_itself_is_shown() {
        let readable = Readable::default();
        assert!(readable.shows(&entry(Outcome::Granted, "EHR", EHR)));
        assert!(readable.shows(&entry(Outcome::Granted, "ACCESS_LOG", EHR)));
        let wide = format!("restriction:{}", marks::EHR_WIDE);
        assert!(readable.shows(&entry(Outcome::Granted, "EHR", &wide)));
        for result in [Outcome::Refused, Outcome::Failed] {
            assert!(!readable.shows(&entry(result, "EHR", EHR)), "{result:?}");
        }
    }

    /// An object is shown when it may be read, under a register's name too.
    #[test]
    fn an_object_is_shown_when_it_may_be_read() {
        let object = VoId(OBJECT.parse().expect("a uuid"));
        let none = Readable::default();
        let one = Readable {
            objects: BTreeSet::from([object]),
            ..Readable::default()
        };
        for id in [OBJECT.to_owned(), format!("restriction:{OBJECT}")] {
            for class in ["EHR", "COMPOSITION", "FOLDER"] {
                let entry = entry(Outcome::Granted, class, &id);
                assert!(one.shows(&entry), "{class} {id}");
                assert!(!none.shows(&entry), "{class} {id}");
            }
        }
        assert!(!one.shows(&entry(Outcome::Granted, "CONTRIBUTION", OBJECT)));
        assert!(!one.shows(&entry(Outcome::Granted, "COMPOSITION", "no-uuid")));
    }

    /// An act on the access settings is never shown.
    #[test]
    fn an_act_on_the_settings_is_not_shown() {
        let readable = Readable {
            objects: BTreeSet::from([VoId(OBJECT.parse().expect("a uuid"))]),
            ..Readable::default()
        };
        for register in SETTINGS {
            for id in [OBJECT, marks::EHR_WIDE] {
                let entry = entry(Outcome::Granted, "EHR", &format!("{register}:{id}"));
                assert!(!readable.shows(&entry), "{register}:{id}");
            }
        }
    }
}
