// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The two views of an access-log record (#5130): the full view a reviewer
//! reads, and the subject view the subject of care and their representative
//! read under EHDS Art. 9(2) (`docs/law/eu/ehds/text.html`).
//!
//! The draft's semantics page (`docs/specifications/access-log`, §Views) fixes the subject view as a reduction of the entry:
//! it keeps who accessed, when, the action and outcome, the items and
//! categories, the purposes and the grounds, a justification with the reason
//! its accessor stated among them (Art. 9(2)(a) to (c), Art. 11(5)), and
//! leaves out the credential, the delegation chain, the binding
//! outcome, the channel, the query text and its digest, the security labels,
//! `other_details`, each origin's endpoint and the link, and of a refusal its
//! reason and the text that names what decided it: EHDS Art. 9(2) names who,
//! when and which data, and no reason. An entry about data
//! held from the person under Art. 3(3) is left out of the subject view until
//! the hold ends, and a representative is not shown what could tell of data the
//! person keeps from them ([`LogReader::left_out`]). Where the deployment may
//! delay the person's access, the person is not shown how many rows or objects
//! an access answered, nor the name of a stored query, nor the categories of an
//! access that does not name its objects, nor its grounds and the reason its accessor
//! stated. Where the controller's `ACCESS_POLICY` declares an Art.
//! 9(3) restriction, the subject view of an entry whose accessor is of a kind
//! it names withholds the accessor attributes it names (#5570); the full entry
//! is unchanged. No openEHR spec governs the access log: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the subject view is the entry's ITS-JSON form with members left out, which no \
              generated type carries: the draft model holds the link as mandatory"
)]

use std::collections::{BTreeMap, BTreeSet};

use ehds_logging::withheld::Holds;
use jiff::Timestamp;
use serde_json::Value;

use crate::ids::EhrId;
use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
use openehr_base::v1_3::base_types::identification::object_ref::ObjectRef;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_rm::draft::access_control::access_control::access_policy::AccessPolicy;
use openehr_rm::draft::access_control::terminology::{Term, Withheld};
use openehr_rm::draft::access_log::access_log::access_log_entry::AccessLogEntry;
use openehr_rm::draft::access_log::access_log::access_log_record::AccessLogRecord;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;

/// The members of the entry the subject view leaves out.
const ENTRY_WITHHELD: [&str; 3] = ["channel", "security_labels", "other_details"];
/// The members of `ACCESSOR` the subject view leaves out.
const ACCESSOR_WITHHELD: [&str; 3] = ["credential", "delegation", "binding"];
/// The members of `ACCESS_OUTCOME` the subject view leaves out: on every
/// refusal, since a reason left out of some alone would tell of an exclusion
/// or a marking, which are the controller's to know.
const OUTCOME_WITHHELD: [&str; 2] = ["reason", "description"];
/// The members of `ACCESS_QUERY` the subject view leaves out.
const QUERY_WITHHELD: [&str; 2] = ["text", "text_digest"];
/// The members of each item's `ACCESS_ORIGIN` the subject view leaves out.
const ORIGIN_WITHHELD: [&str; 1] = ["endpoint"];
/// The members of the entry a representative is not shown beside those, nor the person
/// whose access may be delayed where the entry does not name its objects
/// ([`names_objects`]): the grounds, one for each directive or rule that admitted an
/// access or was lifted for what it reached, with the accessor's words on why. The
/// purposes tell of an emergency without them.
const GROUNDS: [&str; 1] = ["authorisations"];
/// The members of the query left out for a reader from whom data may be kept: how
/// many rows it answered, what they may not read among them, and the stored query's
/// name. An entry stands where a row of the record matched, so the name can say what
/// the record holds.
const QUERY_SUMMARY: [&str; 2] = ["rows", "stored_query"];
/// The members of the outcome left out for the same reason: how many rows or
/// objects the access delivered.
const OUTCOME_COUNT: [&str; 1] = ["delivered"];
/// The members of an item left out where the entry does not name its objects
/// ([`names_objects`]): a summary of all of them.
const ITEM_SUMMARY: [&str; 2] = ["categories", "origins"];
/// The members of the retention left out with [`ITEM_SUMMARY`]: the period is the
/// longest its categories and origins call for.
const RETENTION_SUMMARY: [&str; 1] = ["retain_until"];

/// The classes of an item's object by which an entry names its objects
/// ([`names_objects`]).
pub(crate) const OBJECT_CLASSES: [&str; 2] = ["COMPOSITION", "FOLDER"];

/// The object a read of the register of an EHR's holds from the person is recorded
/// under: an act on the register, which reaches no health data.
///
/// Neither the person nor a representative is shown it, whether or not a document is
/// held at the time (EHDS Art. 3(3) and 9(1), `docs/law/eu/ehds/text.html`). No
/// openEHR spec governs it: our own design.
pub(crate) const HOLDS_READ: &str = "access-delay:ehr-wide";

/// The refusal of a caller who is neither the person nor a reviewer.
pub const LOG_REFUSED: &str = "the access log is read by its subject, their representative, or a \
                               reviewer the admin class admits";

/// Who reads an EHR's access log, which decides what of it they read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogReader {
    /// The subject of care, under EHDS Art. 9(2).
    Person,
    /// The subject of care where the deployment may delay their access to a
    /// document (EHDS Art. 3(3)), whether or not one is held at the time.
    DelayedPerson,
    /// Who reads it for the subject of care, under EHDS Art. 4(2) and 9(2).
    Representative,
    /// A reviewer of the log (EHDS Annex II 3.3).
    Reviewer,
}

/// What a caller may read of the access log, decided from who they are before
/// any log is named (#5131): the same rules as the log's ITS-REST resources.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum LogStanding {
    /// Neither the person nor a reviewer: the log is refused.
    #[default]
    Refused,
    /// The subject of care or their representative, confined to what the log
    /// holds about that person.
    Person(std::sync::Arc<OwnLog>),
    /// A reviewer, who reads the whole log in the full view.
    Reviewer,
}

/// What of the access log is about one person: the entries of their EHRs and
/// those that name their `PERSON`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OwnLog {
    /// The EHRs: the one of a patient's launch context, or each EHR whose
    /// subject reference names the represented `PERSON`; none for a person
    /// without one here.
    pub ehrs: Vec<EhrId>,
    /// The person's `PERSON`, when their login is bound to one, whom an access
    /// to the demographic model names ([`crate::access_log::member`]).
    pub person: Option<uuid::Uuid>,
    /// Whether the caller's query grants are `patient/` grants alone, which
    /// reach an EHR only through the launch context (SMART on openEHR
    /// `master08` §Resource Scopes).
    pub launch_only: bool,
    /// Whether the caller reads it for that person, as their representative.
    pub represented: bool,
}

impl LogStanding {
    /// The standing of the person of `ehrs` and `person`, whose grants are not
    /// confined to a launch context.
    #[must_use]
    pub fn person(ehrs: Vec<EhrId>, person: Option<uuid::Uuid>) -> Self {
        Self::Person(std::sync::Arc::new(OwnLog {
            ehrs,
            person,
            launch_only: false,
            represented: false,
        }))
    }
}

/// `record` as `reader` reads it, `None` when it is not served to them.
///
/// A reviewer reads the full ITS-JSON record, the person the subject view of an entry
/// under `restrictions` without what [`LogReader::left_out`] names; a tombstone is served to the reviewer alone.
///
/// # Errors
/// The serialisation error when the record has no JSON form.
pub fn view_of(
    record: &AccessLogRecord,
    reader: LogReader,
    restrictions: &Restrictions,
) -> Result<Option<Value>, serde_json::Error> {
    match (record, reader) {
        (_, LogReader::Reviewer) => serde_json::to_value(record).map(Some),
        (AccessLogRecord::AccessLogEntry(entry), _) => {
            let named = names_objects(entry);
            let left_out = |at: &[&str]| reader.left_out(at, named);
            let mut view = subject_view(entry, restrictions)?;
            remove(&mut view, left_out(&[]));
            for member in ["query", "outcome", "retention"] {
                if let Some(value) = view.get_mut(member) {
                    remove(value, left_out(&[member]));
                }
            }
            let items = view.get_mut("items").and_then(Value::as_array_mut);
            for item in items.into_iter().flatten() {
                remove(item, left_out(&["items"]));
            }
            Ok(Some(view))
        }
        (AccessLogRecord::AccessLogTombstone(_), _) => Ok(None),
    }
}

impl LogReader {
    /// Whether the path `path` of an entry is left out of every row this reader
    /// selects: as [`Self::denies`], but what an entry that names its objects
    /// shows the person is read of that entry ([`Self::opens_by_entry`]).
    #[must_use]
    pub fn is_unselected(self, path: &[&str], restrictions: &Restrictions) -> bool {
        self.denies(path, restrictions, self == Self::DelayedPerson)
    }

    /// Whether the list `path` reaches is read of the entries that name their
    /// objects and of no other.
    #[must_use]
    pub fn opens_by_entry(self, path: &[&str]) -> bool {
        self == Self::DelayedPerson
            && match path {
                ["items", member, ..] => ITEM_SUMMARY.contains(member),
                [member, ..] => GROUNDS.contains(member),
                [] => false,
            }
    }

    /// Whether what the attribute path `path` reaches is left out for this reader under
    /// `restrictions` ([`subject_withholds`]) of an entry that names its objects when
    /// `named`.
    #[must_use]
    pub fn denies(self, path: &[&str], restrictions: &Restrictions, named: bool) -> bool {
        let left_out = (0..path.len()).any(|depth| {
            let (at, below) = path.split_at(depth);
            below
                .first()
                .is_some_and(|member| self.left_out(at, named).contains(member))
        });
        self != Self::Reviewer && (left_out || subject_withholds(path, restrictions))
    }

    /// The members left out for this reader of the value at `at`, beside those of
    /// the subject view ([`subject_removals`]), in an entry that names its objects
    /// when `named` ([`names_objects`]).
    ///
    /// EHDS Art. 9(2) asks for who accessed, when and which data
    /// (`docs/law/eu/ehds/text.html`), and Art. 9(1) for an emergency access
    /// too: each stays. What goes could tell a representative of data the
    /// directives of the record keep from them, and it goes from every record
    /// alike, since one left out for some would tell which. For the person it goes
    /// while no document is held too (Art. 3(3)): a change would tell of a hold.
    #[must_use]
    pub fn left_out(self, at: &[&str], named: bool) -> &'static [&'static str] {
        match (self, at) {
            (Self::Reviewer | Self::Person, _) => &[],
            (Self::Representative, []) => &GROUNDS,
            (Self::DelayedPerson, []) if !named => &GROUNDS,
            (_, ["query"]) => &QUERY_SUMMARY,
            (_, ["outcome"]) => &OUTCOME_COUNT,
            (_, ["items"]) if !named => &ITEM_SUMMARY,
            (_, ["retention"]) if !named => &RETENTION_SUMMARY,
            _ => &[],
        }
    }
}

/// Whether `entry` has an item and each names its objects, so that its categories,
/// origins and grounds are theirs: a version, a COMPOSITION or a FOLDER.
///
/// Those of a query, an extract, a CONTRIBUTION or the record sum up what it held, and
/// an entry without an item names nothing.
#[must_use]
pub fn names_objects(entry: &AccessLogEntry) -> bool {
    let items = entry.items.as_deref().unwrap_or_default();
    !items.is_empty()
        && items.iter().all(|item| {
            item.version_id.is_some()
                || matches!(&item.object, Some(ObjectRef::ObjectRef(object))
                    if OBJECT_CLASSES.contains(&object.r#type.as_str()))
        })
}

/// Whether the subject view under `restrictions` may leave out what the
/// attribute path `path` of an entry reaches, so a query of the person can
/// neither read nor test it.
///
/// An accessor member `restrictions` withholds from any accessor kind counts
/// as withheld from every entry: a condition cannot tell the kinds apart
/// without reading the member it tests. Our own design (EHDS Art. 9(3)).
#[must_use]
pub fn subject_withholds(path: &[&str], restrictions: &Restrictions) -> bool {
    match path {
        [member, ..] if ENTRY_WITHHELD.contains(member) => true,
        ["accessor", member, ..] => {
            ACCESSOR_WITHHELD.contains(member) || restrictions.withholds_any(member)
        }
        ["outcome", member, ..] => OUTCOME_WITHHELD.contains(member),
        ["query", member, ..] => QUERY_WITHHELD.contains(member),
        ["items", "origins", member, ..] => ORIGIN_WITHHELD.contains(member),
        _ => false,
    }
}

/// The members the subject view leaves out of the value at `at`, in the
/// order [`subject_view`] removes them.
///
/// `at` is the member path from the entry, list elements not counted, and
/// `restricted` the members of the entry's accessor the policy's
/// restrictions withhold.
#[must_use]
pub fn subject_removals<'r>(at: &[&str], restricted: &'r [&'static str]) -> Vec<&'r str> {
    match at {
        [] => ENTRY_WITHHELD.to_vec(),
        ["accessor"] => ACCESSOR_WITHHELD
            .iter()
            .chain(restricted)
            .copied()
            .collect(),
        ["outcome"] => OUTCOME_WITHHELD.to_vec(),
        ["query"] => QUERY_WITHHELD.to_vec(),
        ["items", "origins"] => ORIGIN_WITHHELD.to_vec(),
        _ => Vec::new(),
    }
}

/// An accessor kind as the draft `accessor kind` group names it: the
/// terminology id and the code.
type KindCode = (String, String);

/// The EHDS Art. 9(3) restrictions of the subject view a policy declares.
///
/// They are read from `ACCESS_POLICY.log_restrictions`: per accessor kind, the
/// `ACCESSOR` members the view withholds. With no policy or no restriction,
/// they withhold nothing beyond the subject view's own reduction.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Restrictions {
    withheld: BTreeMap<KindCode, BTreeSet<&'static str>>,
}

impl Restrictions {
    /// The restrictions `policy` declares; none without a policy.
    #[must_use]
    pub fn of(policy: Option<&AccessPolicy>) -> Self {
        let mut withheld: BTreeMap<KindCode, BTreeSet<&'static str>> = BTreeMap::new();
        let restrictions = policy
            .and_then(|policy| policy.log_restrictions.as_deref())
            .unwrap_or_default();
        for restriction in restrictions {
            // NOTE: the policy write refused a code outside `access log withheld` (`Withheld_valid`).
            let members = restriction
                .withheld
                .iter()
                .filter_map(|coded| Withheld::read_coded(coded).ok())
                .map(Withheld::member);
            let members: BTreeSet<&'static str> = members.collect();
            for kind in &restriction.accessor_kinds {
                withheld
                    .entry(kind_code(kind))
                    .or_default()
                    .extend(members.iter().copied());
            }
        }
        Self { withheld }
    }

    /// Whether the policy withholds the `ACCESSOR` member `member` from an
    /// accessor of any kind.
    fn withholds_any(&self, member: &str) -> bool {
        self.withheld
            .values()
            .any(|members| members.contains(member))
    }

    /// The `ACCESSOR` members withheld from an accessor of `kind`.
    /// Restrictions that withhold `members` from every accessor of `kind`.
    #[cfg(test)]
    pub(crate) fn withholding(kind: &DvCodedText, members: &[&'static str]) -> Self {
        let mut withheld = BTreeMap::new();
        withheld.insert(kind_code(kind), members.iter().copied().collect());
        Self { withheld }
    }

    pub(crate) fn members(&self, kind: &DvCodedText) -> impl Iterator<Item = &'static str> + '_ {
        self.withheld
            .get(&kind_code(kind))
            .into_iter()
            .flatten()
            .copied()
    }
}

/// The terminology id and code of `kind`.
fn kind_code(kind: &DvCodedText) -> KindCode {
    (
        kind.defining_code.terminology_id.value.clone(),
        kind.defining_code.code_string.clone(),
    )
}

/// The subject view of `entry` under `restrictions`.
///
/// It is the entry's ITS-JSON form without what serves review and integrity
/// alone, and without the accessor members `restrictions` withholds from an
/// accessor of the entry's kind (EHDS Art. 9(3)).
///
/// # Errors
/// The serialisation error when the entry has no JSON form.
pub fn subject_view(
    entry: &AccessLogEntry,
    restrictions: &Restrictions,
) -> Result<Value, serde_json::Error> {
    let mut value = serde_json::to_value(entry)?;
    remove(&mut value, &ENTRY_WITHHELD);
    if let Some(accessor) = value.get_mut("accessor") {
        remove(accessor, &ACCESSOR_WITHHELD);
        let restricted: Vec<&str> = restrictions.members(&entry.accessor.kind).collect();
        remove(accessor, &restricted);
    }
    if let Some(outcome) = value.get_mut("outcome") {
        remove(outcome, &OUTCOME_WITHHELD);
    }
    if let Some(query) = value.get_mut("query") {
        remove(query, &QUERY_WITHHELD);
    }
    let origins = value
        .get_mut("items")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .filter_map(|item| item.get_mut("origins").and_then(Value::as_array_mut))
        .flatten();
    for origin in origins {
        remove(origin, &ORIGIN_WITHHELD);
    }
    Ok(value)
}

/// Whether `entry` names an object `holds` withholds from the person at
/// `now` (EHDS Art. 3(3)), by its versioned object or by a version of it.
#[must_use]
pub fn withheld(entry: &AccessLogEntry, holds: &Holds, now: Timestamp) -> bool {
    entry
        .items
        .as_deref()
        .unwrap_or_default()
        .iter()
        .flat_map(|item| {
            let object = item.object.as_ref().and_then(object_id);
            let version = item.version_id.as_ref().map(ObjectVersionId::value);
            [object, version]
        })
        .flatten()
        .any(|id| holds.withholds(id, now))
}

/// The id an `OBJECT_REF` an item names carries, as the entry writer writes
/// one: a `HIER_OBJECT_ID` or a local `GENERIC_ID`.
fn object_id(object: &ObjectRef) -> Option<&str> {
    let ObjectRef::ObjectRef(data) = object else {
        return None;
    };
    match &data.id {
        ObjectId::HierObjectId(id) => Some(id.value()),
        ObjectId::GenericId(id) => Some(id.value.as_str()),
        _ => None,
    }
}

/// `value` without the members `names`.
fn remove(value: &mut Value, names: &[&str]) {
    if let Some(members) = value.as_object_mut() {
        for name in names {
            members.remove(*name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shared fixture of the draft's entry.
    const ENTRY: &str =
        include_str!("../../../../crates/openehr-rm/tests/fixtures/draft/access_log_entry.json");

    /// The members of `value` at `prefix`, each as its path.
    fn member_paths(value: &Value, prefix: &[&'static str]) -> Vec<Vec<String>> {
        value
            .as_object()
            .into_iter()
            .flat_map(|members| members.keys())
            .map(|name| {
                let mut path: Vec<String> = prefix.iter().map(|step| (*step).to_owned()).collect();
                path.push(name.clone());
                path
            })
            .collect()
    }

    #[test]
    fn a_path_is_withheld_exactly_when_the_subject_view_leaves_it_out() {
        let entry: AccessLogEntry =
            openehr_its::json::from_canonical_json(ENTRY).expect("the fixture reads");
        let full = serde_json::to_value(&entry).expect("a JSON form");
        let subject = subject_view(&entry, &Restrictions::default()).expect("a subject view");
        let mut paths = member_paths(&full, &[]);
        paths.extend(member_paths(&full["accessor"], &["accessor"]));
        assert!(paths.len() > 10, "the fixture covers the entry: {paths:?}");
        for path in paths {
            let steps: Vec<&str> = path.iter().map(String::as_str).collect();
            let shown = steps
                .iter()
                .try_fold(&subject, |value, step| value.get(*step))
                .is_some();
            assert_eq!(
                subject_withholds(&steps, &Restrictions::default()),
                !shown,
                "{steps:?}"
            );
        }
    }

    /// The stored query of [`named_query`].
    const STORED: &str = "org.example::hiv_screening";

    /// The query of an entry, stored under [`STORED`], that answered two rows.
    fn named_query() -> Value {
        serde_json::json!({ "_type": "ACCESS_QUERY", "stored_query": STORED,
            "language": "AQL", "rows": 2 })
    }

    /// A representative is not shown what could tell of data kept from them, and is
    /// shown who accessed what, when and for which purpose.
    #[test]
    fn a_representative_reads_no_summary_of_what_an_access_held() {
        let view = |entry: &Value| {
            let entry = serde_json::from_value(entry.clone()).expect("the entry reads");
            let record = AccessLogRecord::AccessLogEntry(entry);
            view_of(&record, LogReader::Representative, &Restrictions::default())
                .expect("a JSON form")
                .expect("an entry is served")
        };
        let mut one = serde_json::to_value(entry()).expect("a JSON form");
        one["items"][0]["categories"] = serde_json::json!([one["action"].clone()]);
        one["query"] = named_query();
        one["outcome"]["delivered"] = 2.into();
        let shown = view(&one);
        for member in ["accessor", "time_recorded", "items", "purposes"] {
            assert!(shown.get(member).is_some(), "{member}: {shown}");
        }
        assert!(shown.get("authorisations").is_none(), "{shown}");
        assert!(shown["query"].get("rows").is_none(), "{shown}");
        assert!(shown["query"].get("stored_query").is_none(), "{shown}");
        assert_eq!(shown["query"]["language"], "AQL", "{shown}");
        assert!(shown["outcome"].get("delivered").is_none(), "{shown}");
        for member in ["categories", "origins"] {
            assert!(shown["items"][0].get(member).is_some(), "{member}: {shown}");
        }
        let item = crate::access_log::entry::read_item("EHR", EHR, true);
        let mut whole = one.clone();
        for (member, value) in serde_json::to_value(item)
            .expect("JSON")
            .as_object()
            .expect("an item")
        {
            whole["items"][0][member] = value.clone();
        }
        whole["items"][0]
            .as_object_mut()
            .expect("an item")
            .remove("version_id");
        let shown = view(&whole);
        for member in ["categories", "origins"] {
            assert!(shown["items"][0].get(member).is_none(), "{member}: {shown}");
        }
        for path in [
            &["authorisations", "reason"][..],
            &["query", "rows"],
            &["query", "stored_query"],
            &["outcome", "delivered"],
            &["retention", "retain_until", "value"],
            &["items", "categories", "value"],
            &["items", "origins", "system_id", "value"],
        ] {
            let none = Restrictions::default();
            assert!(
                LogReader::Representative.denies(path, &none, false),
                "{path:?}"
            );
            assert!(!LogReader::Person.denies(path, &none, false), "{path:?}");
        }
    }

    /// Where the person's access may be delayed they are shown no count and no query
    /// name of any entry, and the categories and grounds of one that names its objects
    /// alone.
    #[test]
    fn a_person_whose_access_may_be_delayed_reads_the_categories_of_named_objects() {
        let shown = |class: &str, id: &str, reader: LogReader| {
            let mut entry = serde_json::to_value(entry()).expect("a JSON form");
            entry["query"] = named_query();
            entry["outcome"]["delivered"] = 2.into();
            let item = crate::access_log::entry::read_item(class, id, true);
            let mut item = serde_json::to_value(item).expect("JSON");
            item["categories"] = serde_json::json!([entry["action"].clone()]);
            entry["items"] = serde_json::json!([item]);
            let entry = serde_json::from_value(entry).expect("the entry reads");
            view_of(
                &AccessLogRecord::AccessLogEntry(entry),
                reader,
                &Restrictions::default(),
            )
            .expect("a JSON form")
            .expect("an entry is served")
        };
        for (class, named) in [
            ("COMPOSITION", true),
            ("CONTRIBUTION", false),
            ("EHR", false),
            ("EXTRACT", false),
        ] {
            let person = shown(class, EHR, LogReader::Person);
            assert_eq!(person["query"]["rows"], 2, "{person}");
            assert_eq!(person["query"]["stored_query"], STORED, "{person}");
            assert_eq!(person["outcome"]["delivered"], 2, "{person}");
            assert!(person["items"][0].get("categories").is_some(), "{person}");
            let delayed = shown(class, EHR, LogReader::DelayedPerson);
            assert!(delayed["query"].get("rows").is_none(), "{delayed}");
            assert!(!delayed.to_string().contains(STORED), "{delayed}");
            assert!(delayed["outcome"].get("delivered").is_none(), "{delayed}");
            assert_eq!(
                delayed["items"][0].get("categories").is_some(),
                named,
                "{delayed}"
            );
            let kept = delayed["retention"].get("retain_until").is_some();
            assert_eq!(kept, named, "{delayed}");
            assert!(person.get("authorisations").is_some(), "{person}");
            let grounds = person.get("authorisations").filter(|_| named);
            assert_eq!(delayed.get("authorisations"), grounds, "{class}");
            for member in ["accessor", "time_recorded", "action", "purposes"] {
                assert_eq!(delayed.get(member), person.get(member), "{class}: {member}");
            }
        }
    }

    /// An entry without an item names no document, so it shows a person whose access may
    /// be delayed no ground either.
    #[test]
    fn an_entry_without_an_item_shows_a_delayed_person_no_ground() {
        let mut entry = entry();
        assert!(names_objects(&entry), "the fixture names its document");
        entry.items = None;
        assert!(!names_objects(&entry));
        let shown = |reader| {
            let record = AccessLogRecord::AccessLogEntry(entry.clone());
            view_of(&record, reader, &Restrictions::default())
                .expect("a JSON form")
                .expect("an entry is served")
        };
        assert!(shown(LogReader::Person).get("authorisations").is_some());
        let delayed = shown(LogReader::DelayedPerson);
        assert!(delayed.get("authorisations").is_none(), "{delayed}");
        assert!(delayed.get("purposes").is_some(), "{delayed}");
    }

    /// The grounds are selected of the entries that name their document and tested of
    /// none, since a condition cannot tell the entries apart.
    #[test]
    fn a_delayed_person_selects_grounds_by_entry_and_tests_none() {
        let none = Restrictions::default();
        let reader = LogReader::DelayedPerson;
        for path in [&["authorisations"][..], &["authorisations", "reason"]] {
            assert!(reader.opens_by_entry(path), "{path:?}");
            assert!(!reader.is_unselected(path, &none), "{path:?}");
            assert!(reader.denies(path, &none, false), "{path:?}");
            assert!(!LogReader::Person.opens_by_entry(path), "{path:?}");
            assert!(!LogReader::Person.denies(path, &none, false), "{path:?}");
        }
        assert!(!reader.opens_by_entry(&["purposes"]));
    }

    /// The EHR an item of the record itself names.
    const EHR: &str = "7d44b88c-4199-4bad-97dc-d78268e01398";

    #[test]
    fn a_refusal_is_told_without_its_reason() {
        let mut entry = serde_json::to_value(entry()).expect("a JSON form");
        let mut reason = entry["outcome"]["result"].clone();
        reason["value"] = "refused-excluded".into();
        reason["defining_code"]["code_string"] = "refused-excluded".into();
        entry["outcome"]["reason"] = reason;
        entry["outcome"]["description"] =
            serde_json::json!({ "_type": "DV_TEXT", "value": "exclusion 1 of EHR_ACCESS" });
        let entry: AccessLogEntry = serde_json::from_value(entry).expect("the entry reads");
        let view = subject_view(&entry, &Restrictions::default()).expect("the view");
        assert!(view["outcome"].get("result").is_some(), "{view}");
        assert!(!view.to_string().contains("exclu"), "{view}");
        for member in ["reason", "description"] {
            let path = ["outcome", member, "value"];
            assert!(subject_withholds(&path, &Restrictions::default()));
        }
        assert!(!subject_withholds(
            &["outcome", "result", "value"],
            &Restrictions::default()
        ));
        assert_eq!(
            subject_removals(&["outcome"], &[]),
            ["reason", "description"]
        );
    }

    /// The shared entry fixture: a professional's read, `person` its
    /// accessor kind.
    fn entry() -> AccessLogEntry {
        serde_json::from_str(include_str!(
            "../../../../crates/openehr-rm/tests/fixtures/draft/access_log_entry.json"
        ))
        .expect("the fixture reads")
    }

    /// A policy whose one restriction withholds `withheld` from accessors of
    /// `kinds`.
    fn policy(kinds: &[&str], withheld: &[&str]) -> AccessPolicy {
        let coded = |terminology: &str, code: &str| {
            serde_json::json!({ "_type": "DV_CODED_TEXT", "value": code,
                "defining_code": { "_type": "CODE_PHRASE",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology },
                    "code_string": code } })
        };
        let access = openehr_rm::draft::access_control::terminology::TERMINOLOGY_ID_ACCESS;
        serde_json::from_value(serde_json::json!({
            "_type": "ACCESS_POLICY",
            "name": { "_type": "DV_TEXT", "value": "Policy" },
            "archetype_node_id": "openEHR-EHR-ACCESS_POLICY.controller.v1",
            "controller": { "_type": "PARTY_REF", "namespace": "demographic",
                "type": "ORGANISATION",
                "id": { "_type": "HIER_OBJECT_ID", "value": "2c3d4e5f-6a7b-4c8d-9e0f-a1b2c3d4e5f7" } },
            "care_relationship_required": false,
            "purpose_required": false,
            "log_restrictions": [{ "_type": "ACCESS_LOG_RESTRICTION",
                "name": { "_type": "DV_TEXT", "value": "Restriction" },
                "archetype_node_id": "id11",
                "accessor_kinds": kinds.iter().map(|kind| coded(access, kind)).collect::<Vec<_>>(),
                "withheld": withheld.iter().map(|code| coded(access, code)).collect::<Vec<_>>(),
                "legal_grounds": [coded("urn:example:national-law", "art-1")] }]
        }))
        .expect("the policy reads")
    }

    #[test]
    fn a_declared_restriction_withholds_its_members_for_its_accessor_kind() {
        let restrictions = Restrictions::of(Some(&policy(
            &["person"],
            &["accessor_party", "accessor_provider"],
        )));
        let view = subject_view(&entry(), &restrictions).expect("the view");
        assert!(view["accessor"].get("party").is_none(), "{view}");
        assert!(view["accessor"].get("provider").is_none(), "{view}");
        assert_eq!(view["accessor"]["kind"]["value"], "person", "{view}");
        assert!(view.get("time_recorded").is_some(), "{view}");
    }

    #[test]
    fn a_member_a_policy_restricts_is_withheld_from_a_query_of_the_person() {
        let restrictions = Restrictions::of(Some(&policy(&["organisation"], &["accessor_party"])));
        let party = ["accessor", "party", "external_ref", "id", "value"];
        assert!(subject_withholds(&party, &restrictions));
        assert!(!subject_withholds(&party, &Restrictions::default()));
        assert!(!subject_withholds(
            &["accessor", "kind", "value"],
            &restrictions
        ));
    }

    #[test]
    fn a_restriction_of_another_accessor_kind_changes_nothing() {
        let unrestricted = subject_view(&entry(), &Restrictions::default()).expect("the view");
        let restrictions = Restrictions::of(Some(&policy(
            &["external person", "organisation"],
            &["accessor_party"],
        )));
        let view = subject_view(&entry(), &restrictions).expect("the view");
        assert_eq!(view, unrestricted);
        assert!(view["accessor"].get("party").is_some(), "{view}");
    }

    #[test]
    fn no_policy_or_no_restriction_withholds_nothing_more() {
        assert_eq!(Restrictions::of(None), Restrictions::default());
        let mut without = policy(&["person"], &["accessor_party"]);
        without.log_restrictions = None;
        assert_eq!(Restrictions::of(Some(&without)), Restrictions::default());
        let view = subject_view(&entry(), &Restrictions::default()).expect("the view");
        assert!(view["accessor"].get("party").is_some(), "{view}");
        assert!(view["accessor"].get("provider").is_some(), "{view}");
        assert!(view["accessor"].get("credential").is_none(), "{view}");
    }
}
