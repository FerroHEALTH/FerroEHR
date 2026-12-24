// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What differs between two versions of the `ACCESS_POLICY`, member by
//! member, for the versions page and for the change shown before a commit.
//!
//! Every class is taken apart in full, here and in `views::access_rules`,
//! which writes the scopes, so a member the draft access control package gains
//! fails the build. What the page has no line for (a link, a feeder audit) is
//! compared by its canonical JSON and reported as a change without its text, so
//! no difference is left out. No openEHR specification governs the comparison:
//! our own design.

use openehr_base::containers::NonEmptyVec;
use openehr_its::json::to_canonical_json;
use openehr_rm::draft::access_control::access_control::access_actor_scope::AccessActorScope;
use openehr_rm::draft::access_control::access_control::access_classification::AccessClassification;
use openehr_rm::draft::access_control::access_control::access_conflict_rule::AccessConflictRule;
use openehr_rm::draft::access_control::access_control::access_data_scope::AccessDataScope;
use openehr_rm::draft::access_control::access_control::access_directive::AccessDirective;
use openehr_rm::draft::access_control::access_control::access_justification::AccessJustification;
use openehr_rm::draft::access_control::access_control::access_log_restriction::AccessLogRestriction;
use openehr_rm::draft::access_control::access_control::access_log_retention::AccessLogRetention;
use openehr_rm::draft::access_control::access_control::access_policy::AccessPolicy;
use openehr_rm::draft::access_control::access_control::access_relationship_validity::AccessRelationshipValidity;
use openehr_rm::draft::access_control::access_control::access_relationship_writer::AccessRelationshipWriter;
use openehr_rm::draft::access_control::access_control::access_retention_bound::AccessRetentionBound;
use openehr_rm::draft::access_control::access_control::access_value_set::AccessValueSet;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date_time::DvDateTime;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_duration::DvDuration;
use openehr_rm::v1_2::data_types::quantity::dv_interval::DvInterval;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use openehr_rm::v1_2::data_types::uri::dv_uri::DvUri;
use serde::Serialize;

use crate::views::access_rules::{actor, data, line, span};
use crate::views::composition::text;

/// One attribute of an item and its value, as the comparison writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Line {
    /// The attribute, by its name in the draft package.
    pub attribute: &'static str,
    /// The value.
    pub value: String,
}

/// One member, or one item of a list member, that differs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Change {
    /// The member of `ACCESS_POLICY`, by its name in the draft package.
    pub member: &'static str,
    /// The item's name, `None` for a member that is no list of named items.
    pub item: Option<String>,
    /// The lines only the earlier version holds.
    pub was: Vec<Line>,
    /// The lines only the later version holds.
    pub now: Vec<Line>,
    /// Whether attributes without a line differ too.
    pub other: bool,
}

/// One item of a member, taken apart.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    /// The item's name.
    item: Option<String>,
    /// Its lines.
    lines: Vec<Line>,
    /// The canonical JSON of what has no line.
    rest: String,
}

/// Collects the lines of one item.
#[derive(Debug, Default)]
struct Lines(Vec<Line>);

impl Lines {
    /// Adds `attribute` when `value` is given.
    fn some(mut self, attribute: &'static str, value: Option<String>) -> Self {
        self.0.extend(value.map(|value| Line { attribute, value }));
        self
    }

    /// Adds `attribute` once per value.
    fn each(self, attribute: &'static str, values: impl IntoIterator<Item = String>) -> Self {
        values
            .into_iter()
            .fold(self, |lines, value| lines.some(attribute, Some(value)))
    }

    /// The item named `item`, its unshown attributes in `rest`.
    fn entry(self, item: Option<String>, rest: String) -> Entry {
        Entry {
            item,
            lines: self.0,
            rest,
        }
    }
}

/// A coded value: its rubric with its terminology and code.
fn coded(value: &DvCodedText) -> String {
    let phrase = &value.defining_code;
    format!(
        "{} ({}::{})",
        value.value, phrase.terminology_id.value, phrase.code_string
    )
}

/// Every coded value of a list, none when void.
fn codes(values: Option<&NonEmptyVec<DvCodedText>>) -> impl Iterator<Item = String> + '_ {
    values.into_iter().flatten().map(coded)
}

/// The ISO 8601 text of a duration.
fn duration(value: Option<&DvDuration>) -> Option<String> {
    value.map(|period| period.value.clone())
}

/// Every caller scope of a list, none when void.
fn actors(scopes: Option<&NonEmptyVec<AccessActorScope>>) -> impl Iterator<Item = String> + '_ {
    scopes
        .into_iter()
        .flatten()
        .map(|scope| line(&actor(scope)))
}

/// A data scope in one line, and the canonical JSON of what the line leaves
/// out of when the data were committed.
fn covered(scope: &AccessDataScope) -> (String, String) {
    (line(&data(scope)), beside(scope.recorded.as_ref()))
}

/// Every data scope of a list: its lines, and the canonical JSON of what
/// they leave out.
fn scopes(list: Option<&NonEmptyVec<AccessDataScope>>) -> (Vec<String>, String) {
    let (lines, rest): (Vec<String>, Vec<String>) = list.into_iter().flatten().map(covered).unzip();
    (lines, rest.concat())
}

/// A retention bound in one line.
fn bound(bound: &AccessRetentionBound) -> String {
    let AccessRetentionBound { period, ground } = bound;
    format!("{} {}", period.value, coded(ground))
}

/// A classification taken apart.
fn classification(value: &AccessClassification) -> Entry {
    let AccessClassification {
        name,
        archetype_node_id,
        uid,
        links,
        archetype_details,
        feeder_audit,
        data: scope,
        sensitivities,
        confidentiality,
    } = value;
    let (scope, hidden) = covered(scope);
    Lines::default()
        .some("data", Some(scope))
        .each("sensitivities", codes(sensitivities.as_ref()))
        .some("confidentiality", confidentiality.as_ref().map(coded))
        .entry(
            Some(text(name).to_owned()),
            to_canonical_json(&(
                archetype_node_id,
                uid,
                links,
                archetype_details,
                feeder_audit,
                hidden,
            )),
        )
}

/// A justification taken apart, named by its purposes.
fn justification(value: &AccessJustification) -> Entry {
    let AccessJustification {
        purposes,
        applies_to,
        emergency,
    } = value;
    let named: Vec<&str> = purposes.iter().map(|coded| coded.value.as_str()).collect();
    Lines::default()
        .each("purposes", codes(Some(purposes)))
        .some("emergency", Some(emergency.to_string()))
        .each("applies_to", actors(applies_to.as_ref()))
        .entry(Some(named.join(", ")), String::new())
}

/// A period as its two bounds, a side without one left empty.
fn period(interval: &DvInterval<DvDateTime>) -> String {
    let (from, until) = span(interval);
    format!("{}/{}", from.unwrap_or_default(), until.unwrap_or_default())
}

/// The canonical JSON of what the bounds of `interval` leave out: whether each
/// bound is included, and what a bound says beside its value.
fn beside(interval: Option<&DvInterval<DvDateTime>>) -> String {
    let qualified = |at: Option<&DvDateTime>| {
        at.map(|at| {
            let DvDateTime {
                normal_status,
                normal_range,
                other_reference_ranges,
                magnitude_status,
                accuracy,
                value: _,
            } = at;
            to_canonical_json(&(
                normal_status,
                normal_range,
                other_reference_ranges,
                magnitude_status,
                accuracy,
            ))
        })
    };
    to_canonical_json(&interval.map(|interval| {
        (
            interval.lower_included,
            interval.upper_included,
            qualified(interval.lower.as_ref()),
            qualified(interval.upper.as_ref()),
        )
    }))
}

/// An exception in one line, each attribute it sets by its name, and what the
/// line leaves out.
fn exception(value: &AccessDirective) -> (String, String) {
    let Entry { item, lines, rest } = directive(value);
    let set: Vec<String> = lines
        .iter()
        .map(|line| format!("{} {}", line.attribute, line.value))
        .collect();
    (
        format!("{}: {}", item.unwrap_or_default(), set.join("; ")),
        rest,
    )
}

/// A directive taken apart, each exception in full.
fn directive(value: &AccessDirective) -> Entry {
    let AccessDirective {
        name,
        archetype_node_id,
        uid,
        links,
        archetype_details,
        feeder_audit,
        kind,
        effect,
        applies_to,
        operations,
        purposes,
        data: scoped,
        time_validity,
        emergency_override,
        exceptions,
        instructed_by,
        instructed,
        legal_grounds,
        evidence,
        identifiers,
        details,
    } = value;
    let (scoped, hidden) = scopes(scoped.as_ref());
    let (inside, unshown): (Vec<String>, Vec<String>) =
        exceptions.iter().flatten().map(exception).unzip();
    Lines::default()
        .some("kind", Some(coded(kind)))
        .some("effect", Some(coded(effect)))
        .each("applies_to", actors(applies_to.as_ref()))
        .each("operations", codes(operations.as_ref()))
        .each("purposes", codes(purposes.as_ref()))
        .each("data", scoped)
        .some("time_validity", time_validity.as_ref().map(period))
        .some("emergency_override", Some(emergency_override.to_string()))
        .each("exceptions", inside)
        .each("legal_grounds", codes(legal_grounds.as_ref()))
        .each(
            "identifiers",
            identifiers
                .iter()
                .flatten()
                .map(|identifier| identifier.id.clone()),
        )
        .entry(
            Some(text(name).to_owned()),
            [
                to_canonical_json(&(
                    archetype_node_id,
                    uid,
                    links,
                    archetype_details,
                    feeder_audit,
                    hidden,
                )),
                to_canonical_json(&(
                    beside(time_validity.as_ref()),
                    unshown,
                    instructed_by,
                    instructed,
                    evidence,
                    identifiers,
                    details,
                )),
            ]
            .concat(),
        )
}

/// A log restriction taken apart.
fn restriction(value: &AccessLogRestriction) -> Entry {
    let AccessLogRestriction {
        name,
        archetype_node_id,
        uid,
        links,
        archetype_details,
        feeder_audit,
        accessor_kinds,
        withheld,
        legal_grounds,
    } = value;
    Lines::default()
        .each("accessor_kinds", codes(Some(accessor_kinds)))
        .each("withheld", codes(Some(withheld)))
        .each("legal_grounds", codes(Some(legal_grounds)))
        .entry(
            Some(text(name).to_owned()),
            to_canonical_json(&(
                archetype_node_id,
                uid,
                links,
                archetype_details,
                feeder_audit,
            )),
        )
}

/// The log retention taken apart.
fn retention(value: &AccessLogRetention) -> Entry {
    let AccessLogRetention {
        name,
        archetype_node_id,
        uid,
        links,
        archetype_details,
        feeder_audit,
        in_union,
        period,
        floors,
        ceilings,
    } = value;
    Lines::default()
        .some("in_union", Some(in_union.to_string()))
        .some("period", duration(period.as_ref()))
        .each("floors", floors.iter().flatten().map(bound))
        .each("ceilings", ceilings.iter().flatten().map(bound))
        .entry(
            None,
            to_canonical_json(&(
                name,
                archetype_node_id,
                uid,
                links,
                archetype_details,
                feeder_audit,
            )),
        )
}

/// A relationship validity taken apart.
fn validity(value: &AccessRelationshipValidity) -> Entry {
    let AccessRelationshipValidity {
        roles,
        organisation_types,
        default_period,
        max_period,
        episode_required,
    } = value;
    Lines::default()
        .each("roles", codes(roles.as_ref()))
        .each("organisation_types", codes(organisation_types.as_ref()))
        .some("default_period", duration(default_period.as_ref()))
        .some("max_period", duration(max_period.as_ref()))
        .some(
            "episode_required",
            episode_required.map(|required| required.to_string()),
        )
        .entry(None, String::new())
}

/// A relationship writer taken apart.
fn writer(value: &AccessRelationshipWriter) -> Entry {
    let AccessRelationshipWriter {
        applies_to,
        confidentialities,
    } = value;
    Lines::default()
        .each("applies_to", actors(Some(applies_to)))
        .each("confidentialities", codes(Some(confidentialities)))
        .entry(None, String::new())
}

/// A conflict rule taken apart, named by its conflict.
fn conflict(value: &AccessConflictRule) -> Entry {
    let AccessConflictRule {
        conflict,
        applies_to,
        kinships,
    } = value;
    Lines::default()
        .some("conflict", Some(coded(conflict)))
        .each("applies_to", actors(applies_to.as_ref()))
        .each("kinships", codes(kinships.as_ref()))
        .entry(Some(conflict.value.clone()), String::new())
}

/// A data scope shared across episodes taken apart.
fn shared(value: &AccessDataScope) -> Entry {
    let (scope, rest) = covered(value);
    Lines::default().some("data", Some(scope)).entry(None, rest)
}

/// The text of a `DV_URI`.
fn uri(value: &DvUri) -> &str {
    match value {
        DvUri::DvUri(uri) => &uri.value,
        DvUri::DvEhrUri(uri) => &uri.value,
    }
}

/// A value set binding taken apart, named by what it binds.
fn value_set(value: &AccessValueSet) -> Entry {
    let AccessValueSet { binding, value_set } = value;
    Lines::default()
        .some("value_set", Some(uri(value_set).to_owned()))
        .entry(Some(binding.value.clone()), coded(binding))
}

/// One member of the policy and its items, one for a member that is no list.
type Member = (&'static str, Vec<Entry>);

/// A member of one value, its line under the member's own name.
fn single(member: &'static str, value: Option<String>) -> Member {
    (
        member,
        vec![
            Lines::default()
                .some(member, value)
                .entry(None, String::new()),
        ],
    )
}

/// A member compared by its canonical JSON alone.
fn whole<T: Serialize>(member: &'static str, value: &T) -> Member {
    (
        member,
        vec![Lines::default().entry(None, to_canonical_json(value))],
    )
}

/// Every item of a list member, none when void.
fn items<T>(
    member: &'static str,
    list: Option<&NonEmptyVec<T>>,
    entry: impl Fn(&T) -> Entry,
) -> Member {
    (member, list.into_iter().flatten().map(entry).collect())
}

/// A list of values under the member's own name, one line each.
fn values(member: &'static str, list: impl IntoIterator<Item = String>) -> Member {
    (
        member,
        vec![
            Lines::default()
                .each(member, list)
                .entry(None, String::new()),
        ],
    )
}

/// `policy` taken apart, its members in the order the page draws them.
fn outline(policy: &AccessPolicy) -> Vec<Member> {
    let AccessPolicy {
        name,
        archetype_node_id,
        uid,
        links,
        archetype_details,
        feeder_audit,
        controller,
        classifications,
        care_relationship_required,
        relationship_grace,
        time_zone,
        care_purposes,
        relationship_validity,
        relationship_writers,
        team_targets,
        self_declared_care,
        attested_care,
        caseload,
        episode_shared,
        conflict_rules,
        justifications,
        concealed_confidentialities,
        value_sets,
        purpose_required,
        rules,
        catalogue,
        log_restrictions,
        log_retention,
        details,
    } = policy;
    vec![
        single("name", Some(text(name).to_owned())),
        single(
            "care_relationship_required",
            Some(care_relationship_required.to_string()),
        ),
        single("relationship_grace", duration(relationship_grace.as_ref())),
        single("self_declared_care", duration(self_declared_care.as_ref())),
        values("care_purposes", codes(care_purposes.as_ref())),
        single("purpose_required", Some(purpose_required.to_string())),
        items("justifications", justifications.as_ref(), justification),
        items("classifications", classifications.as_ref(), classification),
        values(
            "concealed_confidentialities",
            codes(concealed_confidentialities.as_ref()),
        ),
        items("rules", rules.as_ref(), directive),
        items("catalogue", catalogue.as_ref(), directive),
        items("log_restrictions", log_restrictions.as_ref(), restriction),
        (
            "log_retention",
            log_retention.iter().map(retention).collect(),
        ),
        items(
            "relationship_validity",
            relationship_validity.as_ref(),
            validity,
        ),
        items(
            "relationship_writers",
            relationship_writers.as_ref(),
            writer,
        ),
        items("conflict_rules", conflict_rules.as_ref(), conflict),
        items("value_sets", value_sets.as_ref(), value_set),
        single("time_zone", time_zone.clone()),
        single("caseload", caseload.map(|narrows| narrows.to_string())),
        items("episode_shared", episode_shared.as_ref(), shared),
        whole("team_targets", team_targets),
        whole("attested_care", attested_care),
        whole("controller", controller),
        whole(
            "details",
            &(
                archetype_node_id,
                uid,
                links,
                archetype_details,
                feeder_audit,
                details,
            ),
        ),
    ]
}

/// The lines of `left` that `right` does not hold.
fn only(left: &[Line], right: &[Line]) -> Vec<Line> {
    left.iter()
        .filter(|line| !right.contains(line))
        .cloned()
        .collect()
}

/// What differs between one member's items: the items both versions hold
/// are left out, two items of one name are compared line by line, and any
/// other is removed or added whole.
fn member_changes(member: &'static str, before: Vec<Entry>, after: Vec<Entry>) -> Vec<Change> {
    if before == after {
        return Vec::new();
    }
    let mut added = after;
    let mut removed = Vec::new();
    for old in before {
        match added.iter().position(|new| *new == old) {
            Some(same) => drop(added.remove(same)),
            None => removed.push(old),
        }
    }
    let mut changes = Vec::new();
    for old in removed {
        let twin = added.iter().position(|new| new.item == old.item);
        let new = twin.map(|position| added.remove(position));
        changes.push(match new {
            Some(new) => Change {
                member,
                was: only(&old.lines, &new.lines),
                now: only(&new.lines, &old.lines),
                other: old.rest != new.rest,
                item: old.item,
            },
            None => Change {
                member,
                was: old.lines,
                now: Vec::new(),
                other: false,
                item: old.item,
            },
        });
    }
    changes.extend(added.into_iter().map(|new| Change {
        member,
        was: Vec::new(),
        now: new.lines,
        other: false,
        item: new.item,
    }));
    if changes.is_empty() {
        // The same items in another order.
        changes.push(Change {
            member,
            item: None,
            was: Vec::new(),
            now: Vec::new(),
            other: true,
        });
    }
    changes
}

/// Everything `after` changes of `before`, empty when they are equal.
#[must_use]
pub fn changes(before: &AccessPolicy, after: &AccessPolicy) -> Vec<Change> {
    outline(before)
        .into_iter()
        .zip(outline(after))
        .flat_map(|((member, before), (_, after))| member_changes(member, before, after))
        .collect()
}

#[cfg(test)]
mod tests {
    use openehr_rm::draft::access_control::access_control::access_policy::AccessPolicy;
    use openehr_rm::v1_2::common::change_control::original_version::OriginalVersion;

    use super::{Change, Line, changes};

    /// The policy of the newest version of the invented history.
    fn policy() -> AccessPolicy {
        let history: Vec<OriginalVersion<AccessPolicy>> = openehr_its::json::from_canonical_json(
            include_str!("../../tests/fixtures/cdr/access-policy-history.json"),
        )
        .expect("the history reads");
        history
            .into_iter()
            .next()
            .and_then(|version| version.data)
            .expect("a policy")
    }

    #[test]
    fn a_policy_does_not_differ_from_itself() {
        assert_eq!(changes(&policy(), &policy()), []);
    }

    #[test]
    fn a_changed_value_is_its_old_and_new_line() {
        let mut after = policy();
        after.care_relationship_required = true;
        let line = |value: &str| {
            vec![Line {
                attribute: "care_relationship_required",
                value: value.to_owned(),
            }]
        };
        assert_eq!(
            changes(&policy(), &after),
            [Change {
                member: "care_relationship_required",
                item: None,
                was: line("false"),
                now: line("true"),
                other: false,
            }]
        );
    }

    #[test]
    fn a_removed_item_is_named_with_its_lines() {
        let mut after = policy();
        let mut list = after
            .classifications
            .take()
            .expect("classifications")
            .into_vec();
        list.remove(0);
        after.classifications = openehr_base::containers::NonEmptyVec::new(list).ok();
        let changes = changes(&policy(), &after);
        assert_eq!(changes.len(), 1);
        let change = changes.first().expect("one change");
        assert_eq!(change.member, "classifications");
        assert_eq!(change.item.as_deref(), Some("Mental health notes"));
        assert_eq!(change.now, []);
        assert_ne!(change.was, []);
    }

    #[test]
    fn an_attribute_without_a_line_is_still_a_change() {
        let mut after = policy();
        after.archetype_node_id = "id1".to_owned();
        assert_eq!(
            changes(&policy(), &after),
            [Change {
                member: "details",
                item: None,
                was: Vec::new(),
                now: Vec::new(),
                other: true,
            }]
        );
    }

    #[test]
    fn a_removed_exception_is_written_with_whom_it_names() {
        let history: Vec<OriginalVersion<AccessPolicy>> = openehr_its::json::from_canonical_json(
            include_str!("../../tests/fixtures/cdr/access-policy-history.json"),
        )
        .expect("the history reads");
        let before = history
            .into_iter()
            .nth(1)
            .and_then(|version| version.data)
            .expect("the first policy");
        let mut after = before.clone();
        let mut rules = after.rules.take().expect("rules").into_vec();
        rules.first_mut().expect("a rule").exceptions = None;
        after.rules = openehr_base::containers::NonEmptyVec::new(rules).ok();
        let changes = changes(&before, &after);
        let [change] = changes.as_slice() else {
            panic!("one change: {changes:?}");
        };
        assert_eq!(change.now, []);
        let [was] = change.was.as_slice() else {
            panic!("one line: {change:?}");
        };
        assert_eq!(was.attribute, "exceptions");
        assert!(
            was.value.starts_with("Except the treating psychiatrist: ")
                && was.value.contains(
                    "role psychiatrist (example_roles::psychiatrist) and relationship care"
                ),
            "{}",
            was.value
        );
    }

    #[test]
    fn the_same_items_in_another_order_are_a_change() {
        let mut after = policy();
        let mut list = after
            .justifications
            .take()
            .expect("justifications")
            .into_vec();
        list.reverse();
        after.justifications = openehr_base::containers::NonEmptyVec::new(list).ok();
        let changes = changes(&policy(), &after);
        assert_eq!(changes.len(), 1);
        assert!(changes.iter().all(|change| change.other));
    }
}
