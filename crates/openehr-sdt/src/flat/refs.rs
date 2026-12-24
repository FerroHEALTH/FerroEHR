// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The defaults of an external reference: `ctx/id_namespace` for
//! `OBJECT_REF.namespace` and `ctx/id_scheme` for `OBJECT_REF.id.scheme`
//! (`simplified_formats/master06-context_information.adoc` §ID Namespace and
//! Scheme), which hold for every reference of the document that states none.

#![expect(
    clippy::disallowed_types,
    reason = "canonical JSON / Simplified Formats operate on the wire value by definition \
              (ITS-JSON; ITS-REST Simplified Formats) — serde_json::Value IS the subject matter \
              (#1694)"
)]

use std::borrow::Cow;

use serde_json::Value;

use crate::flat::ctx::CtxDefaults;
use crate::flat::error::FlatError;
use crate::flat::sim::SimNode;
use crate::flat::typed::{self, Obj, o, s};

/// What the document's context supplies to a reference that leaves it out.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct RefDefaults<'a> {
    namespace: Option<&'a Value>,
    scheme: Option<&'a Value>,
}

impl<'a> RefDefaults<'a> {
    /// The defaults the `ctx` node states itself. A namespace or scheme on
    /// `<root>/composer` is the composer's own and no default.
    pub(crate) fn of(ctx: Option<&'a SimNode>) -> Self {
        let stated = |name: &str| ctx?.child(name)?.bare();
        Self {
            namespace: stated("id_namespace"),
            scheme: stated("id_scheme"),
        }
    }

    /// `node`, a party of the master05 tables, with what it leaves out.
    pub(crate) fn party(self, node: &SimNode) -> Cow<'_, SimNode> {
        if !self.missing(node, PARTY_NAMESPACE) {
            return Cow::Borrowed(node);
        }
        let mut node = node.clone();
        self.complete(&mut node, PARTY_NAMESPACE);
        Cow::Owned(node)
    }

    /// The `occurrences` of the RM attribute family `seg`, each reference among
    /// them with what it leaves out.
    pub(crate) fn family<'n>(self, seg: &str, occurrences: &'n [SimNode]) -> Cow<'n, [SimNode]> {
        if self.namespace.is_none() && self.scheme.is_none() {
            return Cow::Borrowed(occurrences);
        }
        let namespace = match seg {
            "_provider" | "_health_care_facility" | "_participation" | "_other_participation" => {
                PARTY_NAMESPACE
            }
            // master05 §OBJECT_REF spells it `|namespace`.
            "_guideline_id" | "_work_flow_id" => "namespace",
            "_feeder_audit" => return Cow::Owned(self.audits(occurrences)),
            _ => return Cow::Borrowed(occurrences),
        };
        if !occurrences.iter().any(|node| self.missing(node, namespace)) {
            return Cow::Borrowed(occurrences);
        }
        let mut completed = occurrences.to_vec();
        for node in &mut completed {
            self.complete(node, namespace);
        }
        Cow::Owned(completed)
    }

    /// Each `FEEDER_AUDIT` of `occurrences` with the parties of its two system
    /// audits completed (master05 §FEEDER_AUDIT_DETAILS).
    fn audits(self, occurrences: &[SimNode]) -> Vec<SimNode> {
        let mut completed = occurrences.to_vec();
        for audit in completed
            .iter_mut()
            .flat_map(|node| node.children.values_mut())
            .flat_map(|child| &mut child.occurrences)
        {
            for party in ["location", "subject", "provider"] {
                for node in audit
                    .children
                    .get_mut(party)
                    .into_iter()
                    .flat_map(|child| &mut child.occurrences)
                {
                    self.complete(node, PARTY_NAMESPACE);
                }
            }
        }
        completed
    }

    /// Whether `node` identifies something and leaves out what a default holds.
    fn missing(self, node: &SimNode, namespace: &str) -> bool {
        node.attrs.contains_key("id")
            && ((self.namespace.is_some() && !node.attrs.contains_key(namespace))
                || (self.scheme.is_some() && !states_scheme(node)))
    }

    /// Writes the defaults `node` leaves out under its own suffixes.
    fn complete(self, node: &mut SimNode, namespace: &'static str) {
        if !self.missing(node, namespace) {
            return;
        }
        if let Some(scheme) = self.scheme.filter(|_| !states_scheme(node)) {
            node.attrs.insert("id_scheme".into(), scheme.clone());
        }
        if let Some(value) = self
            .namespace
            .filter(|_| !node.attrs.contains_key(namespace))
        {
            node.attrs.insert(namespace.into(), value.clone());
        }
    }
}

/// The master05 §PARTY_IDENTIFIED suffix of a party's namespace.
const PARTY_NAMESPACE: &str = "id_namespace";

/// Whether `node` states a scheme, under either name master05 §OBJECT_REF gives
/// it.
fn states_scheme(node: &SimNode) -> bool {
    node.attrs.contains_key("id_scheme") || node.attrs.contains_key("scheme")
}

/// Whether a reference below `node` states an id and no scheme, so a
/// `ctx/id_scheme` would give it one.
pub(crate) fn any_without_scheme(node: &SimNode) -> bool {
    let reference =
        node.attrs.contains_key(PARTY_NAMESPACE) || node.attrs.contains_key("namespace");
    (reference && node.attrs.contains_key("id") && !states_scheme(node))
        || node
            .children
            .values()
            .flat_map(|child| &child.occurrences)
            .any(any_without_scheme)
}

/// The key family of the participations' ids.
pub(super) const PARTICIPATION_ID: &str = "ctx/participation_id";

/// A PARTY_REF for the `id` the document gives under `key`: a `GENERIC_ID` under
/// a scheme, else a `HIER_OBJECT_ID`.
///
/// # Errors
/// [`FlatError::MissingRequiredSuffix`] naming `ctx/id_namespace` when the
/// document states no namespace, which a reference has to have (BASE
/// `object_ref.adoc`).
pub(super) fn party_ref(
    id: &str,
    key: &str,
    d: &CtxDefaults,
    party_type: &str,
) -> Result<Obj, FlatError> {
    let id_obj = match d.id_scheme.as_deref() {
        Some(scheme) => typed::make("GENERIC_ID", [("value", s(id)), ("scheme", s(scheme))])?,
        None => typed::hier_object_id(id, key)?,
    };
    let namespace = match d.id_namespace.as_deref() {
        Some(namespace) => namespace,
        // NOTE: the published example of master06 §Participation gives ids and no namespace, so
        // these alone take `EHR`: our own design (#8201).
        None if key == PARTICIPATION_ID => "EHR",
        None => {
            return Err(FlatError::MissingRequiredSuffix {
                key: "ctx/id_namespace".to_owned(),
            });
        }
    };
    typed::make(
        "PARTY_REF",
        [
            ("id", o(id_obj)),
            ("namespace", s(namespace)),
            ("type", s(party_type)),
        ],
    )
}
