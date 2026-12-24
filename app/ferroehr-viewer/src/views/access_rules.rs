// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An access directive in full, for every page that shows one.
//!
//! The policy's pages, a record's access settings and the list of what a
//! version changes read a directive here and nowhere else. Each class of the
//! draft access control package is taken apart without `..`, so an attribute
//! the package gains fails the build, and an attribute no page draws is named
//! in [`Directive::undrawn`]. No openEHR specification governs the pages: our
//! own design.

use std::fmt;

use openehr_base::containers::NonEmptyVec;
use openehr_base::v1_3::base_types::identification::object_ref::ObjectRef;
use openehr_rm::draft::access_control::access_control::access_actor_scope::AccessActorScope;
use openehr_rm::draft::access_control::access_control::access_data_scope::AccessDataScope;
use openehr_rm::draft::access_control::access_control::access_directive::AccessDirective;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date_time::DvDateTime;
use openehr_rm::v1_2::data_types::quantity::dv_interval::DvInterval;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use serde::{Serialize, Serializer};

use crate::cdr::parties::id_text;
use crate::views::composition::text;

/// One value of a scope's attribute. A page is sent its text alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Value {
    /// The value in words: a term's text, an identifier, a count.
    pub text: String,
    /// What tells it from another value of the same text: a term's
    /// terminology and code, or the identifiers a count stands for.
    pub code: Option<String>,
}

impl Value {
    /// A value that is its own text.
    fn plain(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            code: None,
        }
    }

    /// A term by its rubric, with its terminology and code.
    fn term(term: &DvCodedText) -> Self {
        let phrase = &term.defining_code;
        Self {
            text: term.value.clone(),
            code: Some(format!(
                "{}::{}",
                phrase.terminology_id.value, phrase.code_string
            )),
        }
    }
}

impl Serialize for Value {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.text)
    }
}

/// One attribute a scope sets and its values, any one of which matches it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Facet {
    /// The attribute, by its model name (`templates`, `care_roles`, ...).
    pub kind: &'static str,
    /// Its values.
    pub values: Vec<Value>,
}

impl Facet {
    /// The attribute and its values in one line, each with its code.
    fn line(&self) -> String {
        let values: Vec<String> = self
            .values
            .iter()
            .map(|value| match &value.code {
                Some(code) => format!("{} ({code})", value.text),
                None => value.text.clone(),
            })
            .collect();
        format!("{} {}", self.kind, values.join(" or "))
    }
}

/// A scope in one line. Every attribute it sets has to match, so they are
/// joined by "and" (`ACCESS_ACTOR_SCOPE`, `ACCESS_DATA_SCOPE`).
#[must_use]
pub fn line(scope: &[Facet]) -> String {
    let facets: Vec<String> = scope.iter().map(Facet::line).collect();
    facets.join(" and ")
}

/// The facet `kind` with `values`, `None` for an attribute that is not set.
fn facet(kind: &'static str, values: Vec<Value>) -> Option<Facet> {
    (!values.is_empty()).then_some(Facet { kind, values })
}

/// The terms of a list, none when void.
fn terms(list: Option<&NonEmptyVec<DvCodedText>>) -> Vec<Value> {
    list.into_iter().flatten().map(Value::term).collect()
}

/// The start and the end of an interval, `None` for a side without a bound.
#[must_use]
pub fn span(interval: &DvInterval<DvDateTime>) -> (Option<String>, Option<String>) {
    let bound = |at: Option<&DvDateTime>, unbounded: bool| {
        at.filter(|_| !unbounded).map(|at| at.value.clone())
    };
    (
        bound(interval.lower.as_ref(), interval.lower_unbounded),
        bound(interval.upper.as_ref(), interval.upper_unbounded),
    )
}

/// The id of the object a reference names.
fn object_text(object: &ObjectRef) -> &str {
    match object {
        ObjectRef::AccessGroupRef(group) => id_text(&group.id),
        ObjectRef::LocatableRef(locatable) => locatable.id.value(),
        ObjectRef::PartyRef(party) => id_text(&party.id),
        ObjectRef::ObjectRef(object) => id_text(&object.id),
    }
}

/// Every attribute a data scope sets. The versioned objects it names are
/// counted for a page and named by [`Value::code`] alone.
#[must_use]
pub fn data(scope: &AccessDataScope) -> Vec<Facet> {
    let AccessDataScope {
        objects,
        templates,
        archetypes,
        categories,
        sensitivities,
        confidentialities,
        origins,
        episodes,
        recorded,
    } = scope;
    let plain = |list: Option<&NonEmptyVec<String>>| -> Vec<Value> {
        list.into_iter()
            .flatten()
            .map(|text| Value::plain(text))
            .collect()
    };
    [
        facet("templates", plain(templates.as_ref())),
        facet(
            "archetypes",
            archetypes
                .iter()
                .flatten()
                .map(|id| Value::plain(&id.value))
                .collect(),
        ),
        facet("categories", terms(categories.as_ref())),
        facet("sensitivities", terms(sensitivities.as_ref())),
        facet("confidentialities", terms(confidentialities.as_ref())),
        facet("origins", plain(origins.as_ref())),
        facet(
            "objects",
            objects
                .iter()
                .map(|objects| {
                    let named: Vec<String> = objects
                        .iter()
                        .map(|object| object_text(object).to_owned())
                        .collect();
                    Value {
                        text: objects.len().to_string(),
                        code: Some(named.join(", ")),
                    }
                })
                .collect(),
        ),
        facet(
            "episodes",
            episodes
                .iter()
                .flatten()
                .map(|episode| Value {
                    text: episode.id.clone(),
                    code: episode.issuer.clone(),
                })
                .collect(),
        ),
        facet(
            "recorded",
            recorded
                .iter()
                .map(|interval| {
                    let (from, until) = span(interval);
                    // ISO 8601 writes an interval with a slash; a side without a bound stays empty.
                    Value::plain(&format!(
                        "{}/{}",
                        from.unwrap_or_default(),
                        until.unwrap_or_default()
                    ))
                })
                .collect(),
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Every attribute a caller scope sets. A party is said by its class for a
/// page and named by [`Value::code`] alone.
#[must_use]
pub fn actor(scope: &AccessActorScope) -> Vec<Facet> {
    let AccessActorScope {
        party,
        role,
        relationship,
        care_roles,
        care_path,
        organisation_type,
        caller_kind,
    } = scope;
    let one =
        |term: Option<&DvCodedText>| -> Vec<Value> { term.into_iter().map(Value::term).collect() };
    [
        facet(
            "party",
            party
                .iter()
                .map(|party| Value {
                    text: party.r#type.clone(),
                    code: Some(id_text(&party.id).to_owned()),
                })
                .collect(),
        ),
        facet("role", one(role.as_ref())),
        facet("relationship", one(relationship.as_ref())),
        facet("care_roles", terms(care_roles.as_ref())),
        facet("care_path", one(care_path.as_ref())),
        facet("organisation_type", one(organisation_type.as_ref())),
        facet("caller_kind", one(caller_kind.as_ref())),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The callers of a list of scopes, any one of which is enough; empty when
/// the list is void.
#[must_use]
pub fn callers(scopes: Option<&NonEmptyVec<AccessActorScope>>) -> Vec<Vec<Facet>> {
    scopes.into_iter().flatten().map(actor).collect()
}

/// The names of the members that are set, of `members` and whether each is.
#[must_use]
pub fn set(members: &[(&'static str, bool)]) -> Vec<&'static str> {
    members
        .iter()
        .filter_map(|(member, set)| set.then_some(*member))
        .collect()
}

/// One directive as a page draws it.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Directive {
    /// The directive's name.
    pub name: String,
    /// `kind`, its code in the `access directive kind` group.
    pub kind: String,
    /// `effect`, `permit` or `deny`.
    pub effect: String,
    /// The data it covers, one list of facets per data scope; empty covers
    /// the whole record.
    pub covers: Vec<Vec<Facet>>,
    /// The callers it names, one list of facets per actor scope; empty
    /// names every caller the kind binds.
    pub names: Vec<Vec<Facet>>,
    /// The operations it applies to, by their code; empty means every one.
    pub operations: Vec<String>,
    /// The purposes of use it applies to, by their text; empty means every
    /// one.
    pub purposes: Vec<String>,
    /// The start of its period, an ISO 8601 date-time.
    pub from: Option<String>,
    /// The end of its period, `None` while it is open.
    pub until: Option<String>,
    /// `emergency_override`.
    pub emergency: bool,
    /// The narrower directives of the opposite effect inside it.
    pub exceptions: Vec<Self>,
    /// The attributes it sets that no page draws, by their model name.
    pub undrawn: Vec<&'static str>,
}

impl fmt::Debug for Directive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Directive")
            .field("kind", &self.kind)
            .field("effect", &self.effect)
            .finish_non_exhaustive()
    }
}

/// The code of a coded text.
#[must_use]
pub fn code(text: &DvCodedText) -> String {
    text.defining_code.code_string.clone()
}

impl From<&AccessDirective> for Directive {
    fn from(directive: &AccessDirective) -> Self {
        let AccessDirective {
            name,
            // The node, its archetype and its own id say nothing of the rule.
            archetype_node_id: _,
            uid: _,
            archetype_details: _,
            links,
            feeder_audit,
            kind,
            effect,
            applies_to,
            operations,
            purposes,
            data: covered,
            time_validity,
            emergency_override,
            exceptions,
            instructed_by,
            instructed,
            legal_grounds,
            evidence,
            identifiers,
            details,
        } = directive;
        let (from, until) = time_validity.as_ref().map_or((None, None), span);
        Self {
            name: text(name).to_owned(),
            kind: code(kind),
            effect: code(effect),
            covers: covered.iter().flatten().map(data).collect(),
            names: callers(applies_to.as_ref()),
            operations: operations.iter().flatten().map(code).collect(),
            purposes: purposes
                .iter()
                .flatten()
                .map(|purpose| purpose.value.clone())
                .collect(),
            from,
            until,
            emergency: *emergency_override,
            exceptions: exceptions.iter().flatten().map(Self::from).collect(),
            undrawn: set(&[
                ("instructed_by", instructed_by.is_some()),
                ("instructed", instructed.is_some()),
                ("legal_grounds", legal_grounds.is_some()),
                ("evidence", evidence.is_some()),
                ("identifiers", identifiers.is_some()),
                ("links", links.is_some()),
                ("feeder_audit", feeder_audit.is_some()),
                ("details", details.is_some()),
            ]),
        }
    }
}

#[cfg(test)]
mod tests {
    use openehr_its::json::from_canonical_json;
    use openehr_rm::draft::access_control::access_control::access_actor_scope::AccessActorScope;
    use openehr_rm::draft::access_control::access_control::access_directive::AccessDirective;

    use super::{Directive, Facet, actor, line};

    /// A coded text of an invented terminology.
    fn term(rubric: &str, code: &str) -> String {
        format!(
            r#"{{"_type":"DV_CODED_TEXT","value":"{rubric}","defining_code":{{"_type":"CODE_PHRASE","terminology_id":{{"_type":"TERMINOLOGY_ID","value":"example"}},"code_string":"{code}"}}}}"#
        )
    }

    /// A caller scope with the attributes `set` writes.
    fn scope(set: &str) -> AccessActorScope {
        from_canonical_json(&format!(r#"{{"_type":"ACCESS_ACTOR_SCOPE",{set}}}"#))
            .expect("a caller scope")
    }

    /// The JSON of a directive of `effect` named `name`, with the attributes `set` writes.
    fn json(name: &str, effect: &str, set: &str) -> String {
        format!(
            r#"{{"_type":"ACCESS_DIRECTIVE","name":{{"_type":"DV_TEXT","value":"{name}"}},"archetype_node_id":"id15","kind":{},"effect":{},"emergency_override":false{set}}}"#,
            term("controller rule", "controller_rule"),
            term(effect, effect),
        )
    }

    /// A deny with the attributes `set` writes.
    fn deny(set: &str) -> Directive {
        let directive: AccessDirective =
            from_canonical_json(&json("Example", "deny", set)).expect("a directive");
        Directive::from(&directive)
    }

    /// The line of each scope of `scopes`.
    fn lines(scopes: &[Vec<super::Facet>]) -> Vec<String> {
        scopes.iter().map(|scope| line(scope)).collect()
    }

    #[test]
    fn a_caller_scope_says_every_attribute_it_sets() {
        let scope = scope(&format!(
            r#""role":{},"organisation_type":{}"#,
            term("nurse", "n"),
            term("emergency department", "ed")
        ));
        assert_eq!(
            line(&actor(&scope)),
            "role nurse (example::n) and organisation_type emergency department (example::ed)"
        );
    }

    #[test]
    fn care_roles_alone_name_no_party() {
        let scope = scope(&format!(
            r#""care_roles":[{},{}]"#,
            term("treating physician", "tp"),
            term("case manager", "cm")
        ));
        assert_eq!(
            line(&actor(&scope)),
            "care_roles treating physician (example::tp) or case manager (example::cm)"
        );
    }

    #[test]
    fn a_care_path_alone_names_no_party() {
        let scope = scope(&format!(r#""care_path":{}"#, term("team", "team")));
        assert_eq!(line(&actor(&scope)), "care_path team (example::team)");
    }

    #[test]
    fn a_party_is_sent_to_a_page_by_its_class_alone() {
        let scope = scope(
            r#""party":{"_type":"PARTY_REF","namespace":"demographic","type":"PERSON","id":{"_type":"HIER_OBJECT_ID","value":"4a1c7e52-0b3d-4f6a-9c2e-1d8b5a7f3e01"}}"#,
        );
        let facets = actor(&scope);
        assert_eq!(
            serde_json::to_string(&facets).expect("the props"),
            r#"[{"kind":"party","values":["PERSON"]}]"#
        );
        assert_eq!(
            line(&facets),
            "party PERSON (4a1c7e52-0b3d-4f6a-9c2e-1d8b5a7f3e01)"
        );
    }

    #[test]
    fn a_directive_that_limits_nothing_covers_everything() {
        let directive = deny("");
        assert_eq!(directive.names, Vec::<Vec<Facet>>::new());
        assert_eq!(directive.covers, Vec::<Vec<Facet>>::new());
        assert_eq!(directive.operations, Vec::<String>::new());
        assert_eq!(directive.purposes, Vec::<String>::new());
        assert_eq!((directive.from, directive.until), (None, None));
        assert_eq!(directive.exceptions, Vec::<Directive>::new());
        assert_eq!(directive.undrawn, Vec::<&str>::new());
    }

    #[test]
    fn a_rule_limited_to_one_archetype_says_which() {
        let directive = deny(
            r#","data":[{"_type":"ACCESS_DATA_SCOPE","archetypes":[{"_type":"ARCHETYPE_ID","value":"openEHR-EHR-COMPOSITION.mental_health_note.v1"}]}]"#,
        );
        assert_eq!(
            lines(&directive.covers),
            ["archetypes openEHR-EHR-COMPOSITION.mental_health_note.v1"]
        );
    }

    #[test]
    fn a_data_scope_says_where_and_when_the_data_came_from() {
        let directive = deny(
            r#","data":[{"_type":"ACCESS_DATA_SCOPE","origins":["lab.example.org"],"recorded":{"_type":"DV_INTERVAL","lower":{"_type":"DV_DATE_TIME","value":"2026-01-01T00:00:00Z"},"lower_unbounded":false,"upper_unbounded":true,"lower_included":true,"upper_included":false}}]"#,
        );
        assert_eq!(
            lines(&directive.covers),
            ["origins lab.example.org and recorded 2026-01-01T00:00:00Z/"]
        );
    }

    #[test]
    fn a_directive_says_its_operations_its_purposes_and_its_period() {
        let directive = deny(&format!(
            r#","operations":[{}],"purposes":[{}],"time_validity":{{"_type":"DV_INTERVAL","lower":{{"_type":"DV_DATE_TIME","value":"2026-01-01T00:00:00Z"}},"upper":{{"_type":"DV_DATE_TIME","value":"2026-07-01T00:00:00Z"}},"lower_unbounded":false,"upper_unbounded":false,"lower_included":true,"upper_included":false}}"#,
            term("export", "export"),
            term("research", "HRESCH")
        ));
        assert_eq!(directive.operations, ["export"]);
        assert_eq!(directive.purposes, ["research"]);
        assert_eq!(directive.from.as_deref(), Some("2026-01-01T00:00:00Z"));
        assert_eq!(directive.until.as_deref(), Some("2026-07-01T00:00:00Z"));
    }

    #[test]
    fn an_exception_is_a_directive_inside_the_directive() {
        let permit = json(
            "Except the GP",
            "permit",
            &format!(
                r#","applies_to":[{{"_type":"ACCESS_ACTOR_SCOPE","role":{}}}]"#,
                term("general practitioner", "gp")
            ),
        );
        let directive = deny(&format!(r#","exceptions":[{permit}]"#));
        let [exception] = directive.exceptions.as_slice() else {
            panic!("one exception: {directive:?}");
        };
        assert_eq!(exception.name, "Except the GP");
        assert_eq!(exception.effect, "permit");
        assert_eq!(
            lines(&exception.names),
            ["role general practitioner (example::gp)"]
        );
    }

    #[test]
    fn an_attribute_no_page_draws_is_named() {
        let directive = deny(&format!(
            r#","legal_grounds":[{}],"instructed":{{"_type":"DV_DATE_TIME","value":"2026-01-01T00:00:00Z"}}"#,
            term("Erasure", "art_17")
        ));
        assert_eq!(directive.undrawn, ["instructed", "legal_grounds"]);
    }
}
