// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The SMART on openEHR requirement of every ITS-REST route.
//!
//! The grammar is the ITS-REST "SMART on openEHR" draft (DEVELOPMENT status,
//! `docs/specs/openehr/ITS-REST/docs/smart_app_launch/master08-scopes.adoc`
//! §Resource Scopes): `<compartment>/<resource>.<permissions>` over three
//! resource families, `template-`, `composition-` and `aql-`. The
//! `ferrohealth-smart` crate parses the token's scopes and decides whether a
//! [`Requirement`] is met; this table is FerroEHR's declaration of which
//! requirement each operation carries.
//!
//! Where the draft is silent these mappings are ours (no openEHR spec governs
//! them: our own design, the crate's rules):
//!
//! - The EHR, its `EHR_STATUS`, its `DIRECTORY` and a `CONTRIBUTION` have no
//!   family of their own; they are the EHR's data, so each is held to the
//!   `composition-` family with the operation's permission over every template.
//!   Each member of a `CONTRIBUTION` needs beside it what the route that makes
//!   its change alone needs, checked once the set is planned
//!   (`ferroehr::service::ehr::scope`). So does each container of an extract that
//!   is imported into an EHR, once the store tells whether it holds the object.
//!   The parties of an extract need what the DEMOGRAPHIC API needs: an import
//!   without it is refused, and an export masks them. An upload that replaces a
//!   stored ADL 1.4 archetype needs an update of the `template-` family.
//! - A COMPOSITION operation names its template only in its body or in the
//!   stored version, so the policy-enforcement point checks it once the
//!   template is known ([`Need::Composition`]). A tag operation is metadata of
//!   the EHR's data and is held to every template.
//! - The DEMOGRAPHIC API has no family: a client whose `ACTOR` the CDR grants
//!   `access_demographic` ([`Need::Demographic`]), or a caller holding the
//!   product scope, reaches it. A patient's own credential also writes a
//!   standalone `PARTY_RELATIONSHIP` ([`Need::Representation`]), which the
//!   party protection holds to a representation of the patient. The ADMIN API needs the product scope, except the outbox
//!   feed, which needs [`OUTBOX_SCOPE`] alone, so a feed reader reaches no
//!   other admin route and no admin caller reads the feed by default, and the
//!   existence check, which needs [`EXISTENCE_SCOPE`] alone.
//! - A `patient/` grant is checked here for its resource family and
//!   permission alone. The token's launch context (`master07 §Context
//!   Selection`) becomes the caller's own EHR, and the access evaluator alone
//!   confines a subject caller to it on every route that names an EHR
//!   (`refused-not-subject`, #5606). A representative is confined the same
//!   way, by the evaluator alone, to the EHR of the subject it represents
//!   (`refused-not-represented`, #5609).
//! - A route the table does not know is refused, so a route mounted without a
//!   classification fails closed.

use std::collections::HashMap;

use ferrohealth_smart::guard::Requirement;
use ferrohealth_smart::openehr::smart_scopes::{Permission, ResourceFamily};
use http::{HeaderMap, Method, Uri};
use openehr_its::rest::decode::query_component_octets;

use crate::api::operation::{CompositionGate, Operation, operation};
use crate::extensions::access::authn::Principal;
use crate::extensions::access::delay::acts_for_the_person;

/// The scope the outbox feed needs: SMART App Launch 2.2.0, Scopes and Launch
/// Context, §Extensibility gives an extension scope the form "any string
/// starting with `__`", as the product scope `__ferroehr.platform` has it.
pub(crate) const OUTBOX_SCOPE: &str = "__ferroehr.outbox";

/// The scope the admin existence check needs, of the same extension form
/// (#7367).
pub(crate) const EXISTENCE_SCOPE: &str = "__ferroehr.ehr_existence";

/// When a route's requirement is checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Need {
    /// Checked by the authentication middleware, before the handler runs.
    Now(Requirement),
    /// A COMPOSITION operation needing `permission` on the `composition-`
    /// family, checked by the policy-enforcement point once the template is
    /// known.
    Composition(Permission),
    /// The DEMOGRAPHIC API: met by a client the CDR grants
    /// `access_demographic`, read from the caller's grants, and otherwise by
    /// the requirement held, the product scope.
    Demographic(Requirement),
    /// A write of a standalone `PARTY_RELATIONSHIP`: met as
    /// [`Need::Demographic`] is, and by the patient's own credential, whose
    /// write the party protection holds to a representation of the patient,
    /// the authorisation of a proxy.
    Representation(Requirement),
}

/// The generated ITS-REST group an operation belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Group {
    /// The EHR group.
    Ehr,
    /// The DEFINITION group.
    Definition,
    /// The DEMOGRAPHIC group.
    Demographic,
    /// The QUERY group.
    Query,
    /// The ADMIN group.
    Admin,
    /// The SYSTEM group.
    System,
}

/// The requirement table of one deployment.
#[derive(Debug)]
pub(crate) struct SmartRoutes {
    /// The generated operation and group of each `(method, full path)`.
    ops: HashMap<(Method, String), (&'static str, Group)>,
    /// The API namespaces.
    namespaces: crate::api::Namespaces,
    /// The product scope (`[auth] product_scope`).
    product_scope: String,
}

impl SmartRoutes {
    /// Returns the table for an API under `base_path`, with the product scope
    /// the deployment configured.
    pub(crate) fn new(namespaces: &crate::api::Namespaces, product_scope: &str) -> Self {
        let mut ops = HashMap::new();
        for (group, table) in [
            (Group::Ehr, openehr_its::rest::generated::ehr::ROUTES),
            (
                Group::Definition,
                openehr_its::rest::generated::definition::ROUTES,
            ),
            (
                Group::Demographic,
                openehr_its::rest::generated::demographic::ROUTES,
            ),
            (Group::Query, openehr_its::rest::generated::query::ROUTES),
            (Group::Admin, openehr_its::rest::generated::admin::ROUTES),
            (Group::System, openehr_its::rest::generated::system::ROUTES),
        ] {
            for (method, path, op) in table {
                let Ok(method) = method.parse::<Method>() else {
                    continue;
                };
                let full = format!("{}{}", namespaces.openehr, crate::api::normalize_path(path));
                ops.insert((method, full), (*op, group));
            }
        }
        Self {
            ops,
            namespaces: namespaces.clone(),
            product_scope: product_scope.to_owned(),
        }
    }

    /// Whether a request with `method` on the matched route template
    /// `matched` is the EHR lookup by subject (ITS-REST EHR API `GET /ehr`).
    pub(crate) fn looks_up_by_subject(&self, method: &Method, matched: Option<&str>) -> bool {
        matched
            .and_then(|matched| self.ops.get(&(method.clone(), matched.to_owned())))
            .is_some_and(|(op, _group)| *op == "ehr_get_by_subject")
    }

    /// Returns what a request with `method` on the matched route template
    /// `matched` needs; `path` is the request path the template matched.
    pub(crate) fn need(&self, method: &Method, matched: Option<&str>, path: &str) -> Need {
        let Some(matched) = matched else {
            return Need::Now(Requirement::Refused);
        };
        if let Some((op, group)) = self.ops.get(&(method.clone(), matched.to_owned())) {
            return self.need_of_op(op, *group, matched, path);
        }
        let relative = self.namespaces.relative(matched).unwrap_or(matched);
        if is_under(relative, "/demographic/party_relationship") && method != Method::GET {
            return Need::Representation(self.product());
        }
        if is_under(relative, "/demographic") {
            return self.demographic();
        }
        if is_under(relative, "/ehr") && relative.ends_with("/notices") {
            // NOTE: our own design (#8189), the notices of a version hold codes of it, so they
            // need the grant of its read, judged once its template is known.
            return Need::Composition(Permission::Read);
        }
        Need::Now(self.extension(method, relative, matched, path))
    }

    /// The requirement of a generated operation.
    fn need_of_op(&self, op: &str, group: Group, template: &str, path: &str) -> Need {
        let named = |name: &str| path_param(template, path, name);
        let row = operation(op);
        let permission = row.map_or(Permission::Read, Operation::permission);
        let requirement = match group {
            Group::Admin => self.product(),
            Group::Demographic => return self.demographic(),
            Group::System => Requirement::Caller,
            Group::Query => Requirement::OpenEhr {
                family: ResourceFamily::Aql,
                permission: Permission::Search,
                resource: named("qualified_query_name"),
            },
            Group::Definition if op.starts_with("definition_query_") => Requirement::OpenEhr {
                family: ResourceFamily::Aql,
                permission,
                resource: named("qualified_query_name"),
            },
            Group::Definition => Requirement::OpenEhr {
                family: ResourceFamily::Template,
                permission,
                resource: named("template_id"),
            },
            Group::Ehr if row.is_some_and(|row| row.composition != CompositionGate::None) => {
                return Need::Composition(permission);
            }
            Group::Ehr => ehr_data(permission),
        };
        Need::Now(requirement)
    }

    /// The requirement of an extension route, outside the generated tables,
    /// by its path relative to the API base.
    fn extension(
        &self,
        method: &Method,
        relative: &str,
        template: &str,
        path: &str,
    ) -> Requirement {
        let under = |root: &str| is_under(relative, root);
        if under("/admin/outbox") {
            return Requirement::Scope(OUTBOX_SCOPE.to_owned());
        }
        if under("/admin/ehr-existence") {
            return Requirement::Scope(EXISTENCE_SCOPE.to_owned());
        }
        if under("/admin") {
            return self.product();
        }
        if under("/definition/archetype") {
            // NOTE: master08 §Resource Scopes names no archetype family; an
            // archetype builds templates, so it is held to the template- family.
            return Requirement::OpenEhr {
                family: ResourceFamily::Template,
                permission: permission_of_method(method),
                resource: None,
            };
        }
        if under("/definition/template") {
            // NOTE: master08 §Resource Scopes, the template conversion reads the stored
            // template, so it carries the template- requirement of the released reads.
            return Requirement::OpenEhr {
                family: ResourceFamily::Template,
                permission: permission_of_method(method),
                resource: path_param(template, path, "template_id"),
            };
        }
        if under("/definition/query") {
            return Requirement::OpenEhr {
                family: ResourceFamily::Aql,
                permission: permission_of_method(method),
                resource: path_param(template, path, "qualified_query_name"),
            };
        }
        if under("/message/export") {
            return ehr_data(Permission::Read);
        }
        if under("/message/import") || under("/message/import-check") {
            return ehr_data(Permission::Create);
        }
        if under("/query/cohort") {
            return Requirement::OpenEhr {
                family: ResourceFamily::Aql,
                permission: Permission::Search,
                resource: None,
            };
        }
        if under("/fhir") {
            return Requirement::Caller;
        }
        if under("/access/purposes") || under("/access/reach") {
            // NOTE: our own design (#6105, #8287), the purposes of use and the caller's own reach
            // name no person's data, so any authenticated caller reads them.
            return Requirement::Caller;
        }
        if under("/access/caller") {
            // NOTE: our own design (#8238), the route tells a caller about themself alone, so
            // any authenticated caller reads it with no grant.
            return Requirement::Caller;
        }
        if under("/access/caller") {
            // NOTE: our own design (#8238), the route tells a caller about themself alone, so
            // any authenticated caller reads it with no grant.
            return Requirement::Caller;
        }
        if under("/ehr") && relative.ends_with("/access-delay/release") {
            // NOTE: EHDS Art. 3(3), releasing a held composition changes what the person
            // reads of it, so it needs the `u` grant of a composition update.
            return ehr_data(Permission::Update);
        }
        if under("/ehr") && path_param(template, path, "ehr_id").is_some() {
            return ehr_data(permission_of_method(method));
        }
        Requirement::Refused
    }

    /// The product scope's requirement.
    fn product(&self) -> Requirement {
        product_requirement(&self.product_scope)
    }

    /// The DEMOGRAPHIC API's need: a client the CDR grants
    /// `access_demographic`, or a caller holding the product scope.
    fn demographic(&self) -> Need {
        Need::Demographic(self.product())
    }
}

/// The requirement of the product scope `scope`, which admits the ADMIN API.
pub(crate) fn product_requirement(scope: &str) -> Requirement {
    Requirement::Scope(scope.to_owned())
}

/// Whether the API-relative path `relative` is `root` or below it.
fn is_under(relative: &str, root: &str) -> bool {
    relative
        .strip_prefix(root)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The requirement on an EHR's data that names no template: the
/// `composition-` family over every template.
pub(crate) const fn ehr_data(permission: Permission) -> Requirement {
    Requirement::OpenEhr {
        family: ResourceFamily::Composition,
        permission,
        resource: None,
    }
}

/// The permission letter of an extension route, by its method.
fn permission_of_method(method: &Method) -> Permission {
    match *method {
        Method::POST => Permission::Create,
        Method::PUT | Method::PATCH => Permission::Update,
        Method::DELETE => Permission::Delete,
        _ => Permission::Read,
    }
}

/// The value of the `{name}` segment of `template` in `path`, decoded.
fn path_param(template: &str, path: &str, name: &str) -> Option<String> {
    let wanted = format!("{{{name}}}");
    template
        .split('/')
        .zip(path.split('/'))
        .find(|(segment, _value)| *segment == wanted)
        .and_then(|(_segment, value)| urlencoding::decode(value).ok())
        .map(std::borrow::Cow::into_owned)
}

/// The EHR a request addresses, for the contact point's confinement: a
/// query's
/// single-EHR scope (the `ehr_id` parameter or the `openehr-ehr-id` header,
/// ITS-REST `query/Request.md` §About the `ehr_id` parameter), otherwise the
/// route's `{ehr_id}` segment.
#[must_use]
pub(crate) fn target_ehr(
    requirement: &Requirement,
    matched: Option<&str>,
    uri: &Uri,
    headers: &HeaderMap,
) -> Option<String> {
    if let Requirement::OpenEhr {
        family: ResourceFamily::Aql,
        ..
    } = requirement
    {
        return uri
            .query()
            .and_then(|query| {
                query.split('&').find_map(|pair| {
                    let (key, value) = pair.split_once('=')?;
                    (key == "ehr_id")
                        .then(|| String::from_utf8(query_component_octets(value)).ok())?
                })
            })
            .or_else(|| {
                headers
                    .get("openehr-ehr-id")
                    .and_then(|value| value.to_str().ok())
                    .map(str::to_owned)
            });
    }
    matched.and_then(|template| path_param(template, uri.path(), "ehr_id"))
}

/// Whether `requirement` is the one of a write to the definitions every user
/// of the server shares: a template, an archetype or a stored query.
pub(crate) const fn writes_a_definition(requirement: &Requirement) -> bool {
    matches!(
        requirement,
        Requirement::OpenEhr {
            family: ResourceFamily::Template | ResourceFamily::Aql,
            permission: Permission::Create | Permission::Update | Permission::Delete,
            ..
        }
    )
}

/// Checks `requirement` for `principal`: the scope check, and that a record's
/// person or their representative writes no shared definition, whatever scope
/// their credential carries.
///
/// A `patient/` grant meets a requirement by its resource family and
/// permission; which EHR it reaches is the access evaluator's decision, on the
/// caller's own EHR from the token's `ehrId` (`master07 §Context Selection`;
/// `master08 §Resource Scopes`: "access is restricted to data within that
/// patient's EHR"). SMART App Launch requires the server to hold the patient
/// context and names no layer, so the evaluator holding it is our own design.
///
/// # Errors
/// The reason the debug log records: the grants do not meet the requirement,
/// or the caller acts for the person and the requirement is a definition's.
pub(crate) fn check(requirement: &Requirement, principal: &Principal) -> Result<(), &'static str> {
    // NOTE: EHDS Art. 3 to 5 give a person rights over their own record, and a definition is
    // no part of one; no openEHR spec governs who writes it: our own design.
    if writes_a_definition(requirement) && acts_for_the_person(principal) {
        return Err("a person or a representative writes no shared definition");
    }
    if requirement.met_by(&principal.access, principal.honoured) {
        Ok(())
    } else {
        Err("the grants do not meet the route's requirement")
    }
}

#[cfg(test)]
mod tests;
