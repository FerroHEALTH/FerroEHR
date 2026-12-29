// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A write of a mapped party: the next version starts from the head and
//! replaces only the paths the mapping names.
//!
//! SCIM provisioning and just-in-time creation write the values of the
//! attributes they map. Everything else the head holds, an unmapped detail,
//! an identifier another system added, a contact, is carried into the new
//! version unchanged. A path the head lacks is created from the template's
//! own node ids and names. No openEHR spec governs a mapping from SCIM or
//! OpenID Connect to a demographic template: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the commit interior carries the canonical \
              fragment the seam produced once; stored-content serving"
)]

use openehr_base::prelude::{HierObjectId, ObjectId, PartyRef, TerminologyId};
use openehr_rm::draft::access_control::terminology::{CareRelationship, Term};
use openehr_rm::prelude::{CodePhrase, DvCodedText, DvIdentifier, DvUri, DvUriData};
use openehr_sdt::flat::build::BuildOptions;
use openehr_sdt::flat::webtemplate::model::{WebTemplate, WebTemplateCodedValue, WebTemplateNode};
use serde_json::{Map, Value};

use crate::error::{ServiceError, Violation};
use crate::ids::VoId;
use crate::party_binding::policy_mark::coded_term;
use crate::service::FerroEhrService;
use crate::service::definition::binding_uri::code_system_and_code;

/// The RM attributes of the demographic model that hold a list.
const LISTS: [&str; 7] = [
    "identities",
    "contacts",
    "addresses",
    "items",
    "relationships",
    "roles",
    "capabilities",
];

impl FerroEhrService {
    /// Returns the body of the next version of a party of `template_id`:
    /// `head` (a new party of the template when `None`) with the data value
    /// of each of `values` set at its path, and nothing else changed.
    ///
    /// A body with no identity takes the template's first `PARTY_IDENTITY`,
    /// with its empty `details`.
    /// Each path names an `ELEMENT` (or its `value`) of the template. Several
    /// identifiers can share one path: a `DV_IDENTIFIER` value replaces the
    /// one of its `type` and `issuer`, and leaves the others as they are.
    ///
    /// # Errors
    /// The [`Self::web_template`] refusals when the template does not
    /// resolve, and a `422` naming the path when the template has no
    /// `ELEMENT` there.
    pub async fn mapped_party_body(
        &self,
        head: Option<&Value>,
        template_id: &str,
        values: &[(String, Value)],
    ) -> Result<Value, ServiceError> {
        let wt = self.web_template(template_id).await?;
        let mut body = match head {
            Some(head) => head.clone(),
            None => new_party(&wt),
        };
        for (path, value) in values {
            set(&mut body, &wt, path, value.clone())?;
        }
        let named = body
            .get("identities")
            .and_then(Value::as_array)
            .is_some_and(|identities| !identities.is_empty());
        if let Some(object) = body.as_object_mut()
            && !named
        {
            object.insert("identities".to_owned(), Value::Array(vec![identity(&wt)?]));
        }
        Ok(body)
    }

    /// Returns the coded text the template `template_id` takes at the `ELEMENT`
    /// `path` for the external term `(system, code)`: the option the template
    /// binds to that term; `None` when it binds none, or more than one.
    ///
    /// The template alone says what its codes mean, so no mapping from one code
    /// system to another is kept here. A binding names its term by a URI of the
    /// `<system>/id/<code>` form (ADL2 `master07.13-adl_terminology.adoc`
    /// §`Term_bindings` Sub-section), or in an OPT 1.4 by a code phrase.
    ///
    /// # Errors
    /// The [`Self::web_template`] refusals when the template does not resolve.
    pub(crate) async fn mapped_bound_value(
        &self,
        template_id: &str,
        path: &str,
        (system, code): (&str, &str),
    ) -> Result<Option<Value>, ServiceError> {
        let wt = self.web_template(template_id).await?;
        let mut bound: Vec<&WebTemplateCodedValue> = super::mapping::options(&wt.tree, path)
            .into_iter()
            .filter(|option| {
                option.term_bindings.values().any(|binding| {
                    code_system_and_code(&binding.value).map_or_else(
                        || binding.terminology_id == system && binding.value == code,
                        |(named, term)| named == system && term == code,
                    )
                })
            })
            .collect();
        bound.dedup_by(|a, b| a.value == b.value);
        let [option] = bound.as_slice() else {
            return Ok(None);
        };
        Ok(Some(openehr_its::json::to_canonical_value(&DvCodedText {
            value: option.label.as_ref().unwrap_or(&option.value).clone(),
            hyperlink: None,
            formatting: None,
            mappings: None,
            language: None,
            encoding: None,
            defining_code: CodePhrase {
                terminology_id: TerminologyId {
                    value: option.terminology.as_deref().unwrap_or("local").to_owned(),
                },
                code_string: option.value.clone(),
                preferred_term: None,
            },
        })))
    }

    /// Returns the data value `text` takes at the `ELEMENT` `path` of
    /// `template_id`, by the RM type the template draws there: a
    /// `DV_IDENTIFIER` of `identifier`'s issuer and type, a `DV_TEXT` or a
    /// `DV_URI`.
    ///
    /// # Errors
    /// The [`Self::web_template`] refusals, and a `422` naming the path when
    /// the template draws no data value there that a text fills.
    pub async fn mapped_text_value(
        &self,
        template_id: &str,
        path: &str,
        text: &str,
        identifier: (&str, &str),
    ) -> Result<Value, ServiceError> {
        let wt = self.web_template(template_id).await?;
        let types = super::mapping::value_types(&wt.tree, path);
        let drawn = |rm_type: &str| types.iter().any(|t| t == rm_type);
        if drawn("DV_IDENTIFIER") {
            let (issuer, identifier_type) = identifier;
            return Ok(openehr_its::json::to_canonical_value(&DvIdentifier {
                issuer: Some(issuer.to_owned()),
                assigner: None,
                id: text.to_owned(),
                r#type: Some(identifier_type.to_owned()),
            }));
        }
        if drawn("DV_TEXT") {
            return Ok(openehr_its::json::to_canonical_value(
                &crate::versioning::audit::dv_text(text),
            ));
        }
        if drawn("DV_URI") {
            return Ok(openehr_its::json::to_canonical_value(&DvUri::DvUri(
                DvUriData {
                    value: text.to_owned(),
                },
            )));
        }
        Err(ServiceError::content_invalid(
            Violation::new(format!(
                "the template draws {} here, which a text does not fill",
                if types.is_empty() {
                    "no data value".to_owned()
                } else {
                    types.join(" or ")
                }
            ))
            .with_path(path),
        ))
    }
}

/// Removes `ELEMENT`s at `path` from the party `body`, reporting whether one
/// was removed.
///
/// With `identifier`, only the one of its `type` and `issuer` goes; without,
/// every one that holds no `DV_IDENTIFIER`, so the identifiers of the
/// selectors that share the path stay.
pub fn clear_mapped_value(body: &mut Value, path: &str, identifier: Option<(&str, &str)>) -> bool {
    let steps: Vec<&str> = path
        .trim_end_matches("/value")
        .trim_start_matches('/')
        .split('/')
        .collect();
    remove_under(body, &steps, identifier)
}

/// Removes, under `node`, the items the last of `steps` names (see
/// [`clear_mapped_value`]) in every node the steps before it reach.
fn remove_under(node: &mut Value, steps: &[&str], identifier: Option<(&str, &str)>) -> bool {
    let Some((step, rest)) = steps.split_first() else {
        return false;
    };
    if rest.is_empty() {
        return remove_at(node, step, identifier);
    }
    let (attribute, node_id) = step_parts(step);
    match node.get_mut(attribute) {
        Some(Value::Array(items)) => items
            .iter_mut()
            .filter(|item| held(item, node_id))
            .fold(false, |removed, item| {
                remove_under(item, rest, identifier) | removed
            }),
        Some(single) if held(single, node_id) => remove_under(single, rest, identifier),
        _ => false,
    }
}

/// Removes the items of the step `step` under `holder` that hold
/// `identifier` (every item when `None`).
fn remove_at(holder: &mut Value, step: &str, identifier: Option<(&str, &str)>) -> bool {
    let (attribute, node_id) = step_parts(step);
    let Some(Value::Array(items)) = holder.get_mut(attribute) else {
        return false;
    };
    let before = items.len();
    items.retain(|item| {
        let slot = identifier_slot(item.get("value"));
        let chosen = match identifier {
            Some((identifier_type, issuer)) => slot == Some((Some(identifier_type), Some(issuer))),
            None => slot.is_none(),
        };
        !(held(item, node_id) && chosen)
    });
    items.len() != before
}

/// A path step as its attribute and its node id predicate.
pub(super) fn step_parts(step: &str) -> (&str, Option<&str>) {
    match step.split_once('[') {
        Some((attribute, predicate)) => (attribute, Some(predicate.trim_end_matches(']'))),
        None => (step, None),
    }
}

/// Whether `item` carries the node id `node_id` (any item when `None`).
pub(super) fn held(item: &Value, node_id: Option<&str>) -> bool {
    node_id.is_none_or(|id| item.get("archetype_node_id").and_then(Value::as_str) == Some(id))
}

/// The data value of the first `ELEMENT` at `path` in the party `body`, the
/// one of `identifier`'s `type` and `issuer` when given.
#[must_use]
pub fn mapped_value<'a>(
    body: &'a Value,
    path: &str,
    identifier: Option<(&str, &str)>,
) -> Option<&'a Value> {
    elements(body, path)
        .into_iter()
        .filter_map(|element| element.get("value"))
        .find(|value| {
            identifier.is_none_or(|(identifier_type, issuer)| {
                identifier_slot(Some(value)) == Some((Some(identifier_type), Some(issuer)))
            })
        })
}

/// The nodes `path` names in the party `body`, with a value or without.
pub(super) fn elements<'a>(body: &'a Value, path: &str) -> Vec<&'a Value> {
    let steps: Vec<&str> = path
        .trim_end_matches("/value")
        .trim_start_matches('/')
        .split('/')
        .collect();
    let mut current = vec![body];
    for step in steps {
        let (attribute, node_id) = step_parts(step);
        current = current
            .into_iter()
            .filter_map(|node| node.get(attribute))
            .flat_map(|slot| match slot {
                Value::Array(items) => items
                    .iter()
                    .filter(|item| held(item, node_id))
                    .collect::<Vec<_>>(),
                single if held(single, node_id) => vec![single],
                _ => Vec::new(),
            })
            .collect();
    }
    current
}

impl FerroEhrService {
    /// Returns the body of a new professional `ROLE` of `template_id`
    /// performed by the `PERSON` `performer`, named under `namespace`.
    ///
    /// The `ROLE` carries the template's first `PARTY_IDENTITY` with its
    /// empty `details`; a template that requires an item in it makes the
    /// `ROLE` incomplete until an administrator fills it.
    ///
    /// # Errors
    /// The [`Self::web_template`] refusals, and a `422` when the template
    /// draws no `PARTY_IDENTITY` with its `details`.
    pub async fn professional_role_body(
        &self,
        template_id: &str,
        performer: VoId,
        namespace: &str,
    ) -> Result<Value, ServiceError> {
        let wt = self.web_template(template_id).await?;
        let mut body = new_party(&wt);
        if let Some(object) = body.as_object_mut() {
            object.insert("identities".to_owned(), Value::Array(vec![identity(&wt)?]));
            object.insert(
                "performer".to_owned(),
                party_ref(namespace, "PERSON", performer),
            );
        }
        Ok(body)
    }
}

impl FerroEhrService {
    /// Returns a membership held by `member`, a `PERSON` of a `GROUP` or a
    /// `GROUP` of the `ORGANISATION` it belongs to, each given as its RM class
    /// and container: an inline `PARTY_RELATIONSHIP` of `archetype_id` whose
    /// `source` is the member and whose `target` is `group`, each named
    /// under `namespace`, named by the coded membership,
    /// `openehr_access::member_of`, when the group is a care team, as RM
    /// `PARTY_RELATIONSHIP.type()` is its `name` (#5617).
    ///
    /// RM demographic master02 §Party Relationships: a relationship is stored
    /// in the version of its source.
    ///
    /// # Errors
    /// The [`Self::web_template`] refusals when the archetype does not
    /// resolve.
    pub async fn membership_body(
        &self,
        archetype_id: &str,
        (member, group): ((&str, VoId), (&str, VoId)),
        namespace: &str,
        care_team: bool,
    ) -> Result<Value, ServiceError> {
        let wt = self.web_template(archetype_id).await?;
        let mut body = new_party(&wt);
        if let Some(object) = body.as_object_mut() {
            object.insert(
                "source".to_owned(),
                party_ref(namespace, member.0, member.1),
            );
            object.insert("target".to_owned(), party_ref(namespace, group.0, group.1));
        }
        if care_team {
            name_coded(&mut body, CareRelationship::MemberOf, "member of");
        }
        Ok(body)
    }
}

/// Names the party or relationship `body` by the access term `term`, reading
/// `rubric`: RM demographic `party.adoc` and
/// `party_relationship.adoc` make `type()` the `name` (`Type_valid`), so the
/// coded name says what kind it is.
pub(super) fn name_coded<T: Term>(body: &mut Value, term: T, rubric: &str) {
    if let Some(object) = body.as_object_mut() {
        object.insert("name".to_owned(), coded_term(term, rubric));
    }
}

/// The canonical `PARTY_REF` to the party container `id` of the RM class
/// `class`, named under `namespace`.
pub(crate) fn party_ref(namespace: &str, class: &str, id: VoId) -> Value {
    openehr_its::json::to_canonical_value(&PartyRef {
        namespace: namespace.to_owned(),
        r#type: class.to_owned(),
        id: ObjectId::HierObjectId(HierObjectId::from(id.0)),
    })
}

/// The first `PARTY_IDENTITY` the template `wt` draws, with its `details`
/// structure, each named as the template names it and holding no item.
///
/// RM demographic `PARTY` requires an identity (`Identities_valid`) and
/// `PARTY_IDENTITY` its `details`; a template that requires an item makes the
/// party incomplete until the item is written.
fn identity(wt: &WebTemplate) -> Result<Value, ServiceError> {
    let undrawn = || {
        ServiceError::content_invalid(
            Violation::new("the template draws no PARTY_IDENTITY with its details")
                .with_path("/identities"),
        )
    };
    let identity = wt
        .tree
        .children
        .iter()
        .find(|child| base_type(&child.rm_type) == "PARTY_IDENTITY")
        .ok_or_else(undrawn)?;
    // NOTE: a web template leaves the structure out and draws its items, so
    // the `details` node id is read from the path of an item under it.
    let identity_path = super::mapping::plain(&identity.aql_path);
    let details_id = identity
        .children
        .iter()
        .find_map(|child| {
            let path = super::mapping::plain(&child.aql_path);
            let rest = path
                .strip_prefix(&identity_path)?
                .strip_prefix("/details[")?;
            rest.split(']').next().map(str::to_owned)
        })
        .ok_or_else(undrawn)?;
    let details = created(
        wt,
        &format!("{identity_path}/details[{details_id}]"),
        "details",
        Some(&details_id),
        false,
    );
    let mut drawn = node(identity);
    if let Some(object) = drawn.as_object_mut() {
        object.insert("details".to_owned(), details);
    }
    Ok(drawn)
}

/// `rm_type` without its generic parameters.
fn base_type(rm_type: &str) -> &str {
    rm_type.split('<').next().unwrap_or(rm_type)
}

/// A party of the template `wt` holding only its root.
fn new_party(wt: &WebTemplate) -> Value {
    let mut root = node(&wt.tree);
    if let Some(object) = root.as_object_mut() {
        object.insert(
            "archetype_details".to_owned(),
            openehr_its::json::to_canonical_value(&openehr_rm::prelude::Archetyped {
                archetype_id: openehr_base::prelude::ArchetypeId {
                    value: wt.tree.node_id.clone().unwrap_or_default(),
                },
                template_id: Some(openehr_base::prelude::TemplateId {
                    value: wt.template_id.clone(),
                }),
                rm_version: BuildOptions::for_template(wt).rm_version.to_owned(),
            }),
        );
    }
    root
}

/// The empty RM node of the template node `wt`: its class, node id and name.
fn node(wt: &WebTemplateNode) -> Value {
    let mut object = Map::new();
    object.insert(
        "_type".to_owned(),
        Value::String(base_type(&wt.rm_type).to_owned()),
    );
    if let Some(node_id) = &wt.node_id {
        object.insert(
            "archetype_node_id".to_owned(),
            Value::String(node_id.clone()),
        );
    }
    let name = wt
        .localized_name
        .clone()
        .or_else(|| wt.name.clone())
        .unwrap_or_else(|| wt.id.clone());
    object.insert(
        "name".to_owned(),
        openehr_its::json::to_canonical_value(&crate::versioning::audit::dv_text(&name)),
    );
    Value::Object(object)
}

/// Sets `value` as the data value of the `ELEMENT` at `path` in `body`,
/// creating each missing node.
///
/// A `DV_IDENTIFIER` replaces only the identifier of its own `type` and
/// `issuer` at the path, and is added beside the others when there is none.
fn set(body: &mut Value, wt: &WebTemplate, path: &str, value: Value) -> Result<(), ServiceError> {
    let element_path = path.trim_end_matches("/value");
    if super::mapping::value_types(&wt.tree, element_path).is_empty() {
        return Err(unmapped(path));
    }
    let steps: Vec<&str> = element_path.trim_start_matches('/').split('/').collect();
    let identifier = identifier_slot(Some(&value));
    let mut current = body;
    let mut walked = String::new();
    for (index, step) in steps.iter().enumerate() {
        let (attribute, node_id) = match step.split_once('[') {
            Some((attribute, predicate)) => (attribute, Some(predicate.trim_end_matches(']'))),
            None => (*step, None),
        };
        walked.push('/');
        walked.push_str(step);
        let last = index + 1 == steps.len();
        let fresh = || created(wt, &walked, attribute, node_id, last);
        let Some(object) = current.as_object_mut() else {
            return Err(unmapped(path));
        };
        let slot = object.entry(attribute.to_owned()).or_insert_with(|| {
            if LISTS.contains(&attribute) {
                Value::Array(Vec::new())
            } else {
                Value::Null
            }
        });
        current = match slot {
            Value::Array(items) => {
                let found = items.iter().position(|item| {
                    node_id.is_none_or(|id| {
                        item.get("archetype_node_id").and_then(Value::as_str) == Some(id)
                    }) && (!last
                        || identifier
                            .is_none_or(|held| identifier_slot(item.get("value")) == Some(held)))
                });
                let index = found.unwrap_or_else(|| {
                    items.push(fresh());
                    items.len().saturating_sub(1)
                });
                items.get_mut(index).ok_or_else(|| unmapped(path))?
            }
            slot => {
                if slot.is_null() {
                    *slot = fresh();
                }
                slot
            }
        };
    }
    let Some(element) = current.as_object_mut() else {
        return Err(unmapped(path));
    };
    element.insert("value".to_owned(), value);
    Ok(())
}

/// The `type` and `issuer` of a `DV_IDENTIFIER` `value`, which tell apart
/// the identifiers of two selectors at one path; `None` for any other value.
/// Both are attributes of the identifier (RM
/// `org.openehr.rm.data_types.dv_identifier.adoc`), and a selector holds the
/// identifiers of one type and issuer set.
fn identifier_slot(value: Option<&Value>) -> Option<(Option<&str>, Option<&str>)> {
    let value = value?;
    (value.get("_type").and_then(Value::as_str) == Some("DV_IDENTIFIER")).then(|| {
        (
            value.get("type").and_then(Value::as_str),
            value.get("issuer").and_then(Value::as_str),
        )
    })
}

/// The node created at `walked`, the step `attribute[node_id]` of a mapped
/// path, the `ELEMENT` when `last`.
fn created(
    wt: &WebTemplate,
    walked: &str,
    attribute: &str,
    node_id: Option<&str>,
    last: bool,
) -> Value {
    let drawn = find(&wt.tree, walked).or_else(|| {
        last.then(|| find(&wt.tree, &format!("{walked}/value")))
            .flatten()
    });
    let class = match (attribute, last) {
        (_, true) => "ELEMENT",
        ("details" | "credentials", false) => "ITEM_TREE",
        ("identities", false) => "PARTY_IDENTITY",
        ("contacts", false) => "CONTACT",
        ("addresses", false) => "ADDRESS",
        ("capabilities", false) => "CAPABILITY",
        _ => "CLUSTER",
    };
    let name = drawn
        .and_then(|node| node.localized_name.clone().or_else(|| node.name.clone()))
        .or_else(|| node_id.map(str::to_owned))
        .unwrap_or_else(|| attribute.to_owned());
    let mut object = Map::new();
    object.insert("_type".to_owned(), Value::String(class.to_owned()));
    if let Some(node_id) = node_id {
        object.insert(
            "archetype_node_id".to_owned(),
            Value::String(node_id.to_owned()),
        );
    }
    object.insert(
        "name".to_owned(),
        openehr_its::json::to_canonical_value(&crate::versioning::audit::dv_text(&name)),
    );
    Value::Object(object)
}

/// The template node at `path`.
fn find<'a>(node: &'a WebTemplateNode, path: &str) -> Option<&'a WebTemplateNode> {
    if super::mapping::plain(&node.aql_path) == path {
        return Some(node);
    }
    node.children.iter().find_map(|child| find(child, path))
}

/// The `422` of a path the template has no `ELEMENT` at.
fn unmapped(path: &str) -> ServiceError {
    ServiceError::content_invalid(
        Violation::new("the template has no ELEMENT at this mapped path").with_path(path),
    )
}
