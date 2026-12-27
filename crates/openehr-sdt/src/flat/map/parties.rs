// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Party, reference, participation and identifier codecs (the
//! `simplified_formats/master05-rm_mapping.adoc` tables for the `PARTY_PROXY`
//! subtypes, `OBJECT_REF`, `PARTICIPATION` and `DV_IDENTIFIER`).

#![expect(
    clippy::disallowed_types,
    reason = "a datum of the simplified wire is a JSON scalar (ITS-REST Simplified Formats); \
              the builders read it into typed RM and the emitters write it (#1694, #6003)"
)]

use std::borrow::Cow;
use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::emit::put;
use super::{data_values, emit};
use crate::flat::error::FlatError;
use crate::flat::instance::{Instance, at};
use crate::flat::sim::SimNode;
use crate::flat::typed::{self, Build, Obj, o, s};
use openehr_rm::v1_2::access;

// ── DV_IDENTIFIER (master05 §DV_IDENTIFIER) ───────────────────────────────────

/// DV_IDENTIFIER → `|id`/`|issuer`/`|assigner`/`|type` attrs on `out`.
pub(super) fn emit_identifier<'a, I: Instance<'a>>(rm: I, out: &mut SimNode) {
    for (field, suffix) in [
        ("id", "id"),
        ("type", "type"),
        ("issuer", "issuer"),
        ("assigner", "assigner"),
    ] {
        if let Some(v) = rm.attr(field).and_then(Instance::to_value) {
            out.attrs.insert(Cow::Borrowed(suffix), v);
        }
    }
}

/// A DV_IDENTIFIER from `|id` (or, per master05 §DV_IDENTIFIER "for the input
/// |id might be left out", the bare value) plus the optional `|issuer` /
/// `|assigner` / `|type`.
pub(super) fn build_identifier(node: &SimNode) -> Result<Obj, FlatError> {
    let mut o = access::construct("DV_IDENTIFIER")?;
    // RM `dv_identifier.adoc` has `id` 1..1, so one given in neither way is refused.
    match node.attrs.get("id").or_else(|| node.bare()) {
        Some(id) => o.put_datum("id", id)?,
        None => {
            return Err(FlatError::MissingRequiredSuffix {
                key: "|id".to_owned(),
            });
        }
    }
    // `issuer`/`assigner`/`type` are optional; only set when present so an empty
    // string is never fabricated (which would break the round-trip).
    for field in ["type", "issuer", "assigner"] {
        if let Some(v) = node.attrs.get(field) {
            o.put_datum(field, v)?;
        }
    }
    Ok(o)
}

/// A DV_IDENTIFIER from `(field, datum)` pairs of `id`/`issuer`/`assigner`/
/// `type` (master05 §PARTICIPATION, master06 §Participation); `id_key` is the
/// key its `id` stands under.
///
/// # Errors
/// [`FlatError::Rm`] for a datum that is no string, and
/// [`FlatError::MissingRequiredSuffix`] naming `id_key` without an `id`.
pub(crate) fn identifier_from_fields(
    fields: &[(&str, &Value)],
    id_key: impl FnOnce() -> String,
) -> Result<Obj, FlatError> {
    let mut o = access::construct("DV_IDENTIFIER")?;
    for (field, value) in fields {
        o.put_datum(field, value)?;
    }
    if !o.is_set("id") {
        return Err(FlatError::MissingRequiredSuffix { key: id_key() });
    }
    Ok(o)
}

// ── OBJECT_REF (master05 §OBJECT_REF) ─────────────────────────────────────────

/// OBJECT_REF → `|type`/`|id`/`|id_scheme`/`|namespace` attrs on `out`.
///
/// NOTE: master05 §OBJECT_REF's table says `|scheme` but every example says
/// `|id_scheme`; this emits the example form, and [`build_object_ref`] reads both.
pub(super) fn emit_object_ref<'a, I: Instance<'a>>(oref: I, out: &mut SimNode) {
    put(out, "type", oref.attr("type"));
    put(out, "id", at(oref, &["id", "value"]));
    put(out, "id_scheme", at(oref, &["id", "scheme"]));
    put(out, "namespace", oref.attr("namespace"));
}

/// The text of a suffix the master05 tables mark `Required: yes`.
///
/// # Errors
/// [`FlatError::MissingRequiredSuffix`] when the document gives none, and
/// [`SimNode::text`]'s refusal of a value that is no text.
pub(crate) fn required<'a>(node: &'a SimNode, suffix: &str) -> Result<&'a str, FlatError> {
    node.text(suffix)?
        .ok_or_else(|| FlatError::MissingRequiredSuffix {
            key: format!("|{suffix}"),
        })
}

/// An OBJECT_REF from `|id` (+ `|type`/`|id_scheme`(or `|scheme`)/`|namespace`).
/// master05 §OBJECT_REF: `type`, `id.value`,
/// `namespace` are required.
///
/// # Errors
/// [`FlatError::MissingRequiredSuffix`] naming the first absent one.
pub(super) fn build_object_ref(node: &SimNode) -> Result<Obj, FlatError> {
    let id = required(node, "id")?;
    let ty = required(node, "type")?;
    let ns = required(node, "namespace")?;
    let scheme = match node.text("id_scheme")? {
        Some(scheme) => Some(scheme),
        None => node.text("scheme")?,
    };
    if let Some(scheme) = scheme {
        return typed::generic_object_ref(ns, ty, id, scheme);
    }
    // NOTE: BASE `object_ref.adoc`, `id` is any OBJECT_ID and only a GENERIC_ID has a scheme, so an
    // id without one is read as the UID it has to be: our own design, no scheme is invented.
    typed::make(
        "OBJECT_REF",
        [
            ("id", o(typed::hier_object_id(id, "|id")?)),
            ("namespace", s(ns)),
            ("type", s(ty)),
        ],
    )
}

// ── PARTY_PROXY family (master05 §§PARTY_SELF, PARTY_IDENTIFIED, PARTY_RELATED) ─

/// Emit `p` as the master05 suffixes, or as `|raw` when its reference type is
/// not the `default_party_type` the builder fills in ([`ref_type_survives`]).
pub(super) fn emit_party_as<'a, I: Instance<'a>>(
    p: I,
    default_party_type: &str,
    out: &mut SimNode,
) {
    if ref_type_survives(p, default_party_type) {
        emit_party(p, out);
    } else if let Some(raw) = p.to_raw() {
        out.raw = Some(raw);
    }
}

/// PARTY_PROXY → inlined `|name`/`|id`/`|id_scheme`/`|id_namespace` attrs on
/// `out`, plus `_identifier:i` and a `/relationship` child.
///
/// A `/relationship` child marks PARTY_RELATED and `|_type` marks PARTY_SELF
/// (master05 §FEEDER_AUDIT_DETAILS: "add /subject|_type: PARTY_SELF"). This is
/// the only emission site of the party `_identifier:i` family.
///
/// NOTE: master05 §PARTY_RELATED's table says `/_relationship` while its
/// examples say `/relationship`; this emits the example form and
/// [`relationship_child`] reads both.
pub(crate) fn emit_party<'a, I: Instance<'a>>(p: I, out: &mut SimNode) {
    if p.rm_type() == Some("PARTY_SELF") {
        out.attrs
            .insert(Cow::Borrowed("_type"), json!("PARTY_SELF"));
    }
    put(out, "name", p.attr("name"));
    put(out, "id", at(p, &["external_ref", "id", "value"]));
    put(out, "id_scheme", at(p, &["external_ref", "id", "scheme"]));
    put(out, "id_namespace", at(p, &["external_ref", "namespace"]));
    if let Some(ids) = p.members("identifiers") {
        for (i, id) in ids.into_iter().enumerate() {
            emit_identifier(
                id,
                out.occurrence_mut(
                    IDENTIFIER_SEGMENT,
                    Some(u32::try_from(i).unwrap_or(u32::MAX)),
                ),
            );
        }
    }
    if let Some(rel) = p.attr("relationship") {
        emit::emit_leaf(
            rel,
            "DV_CODED_TEXT",
            None,
            out.occurrence_mut("relationship", None),
        );
    }
}

/// Build a PARTY_PROXY from a party sim node: `PARTY_SELF` for `|_type`,
/// `PARTY_RELATED` for a `/relationship` child, else `PARTY_IDENTIFIED`
/// (master05). `default_party_type` is the `PARTY_REF.type` for an `|id` with no
/// explicit ref type.
///
/// The relationship child decides the subtype, so it is read here rather than
/// through [`super::build_rm_attr`].
pub(crate) fn build_party(node: &SimNode, default_party_type: &str) -> Result<Obj, FlatError> {
    let relationship = relationship_child(node)?;
    let identifiers = build_party_identifiers(node)?;
    let class = node.text("_type")?;
    let agrees = match class {
        None | Some("PARTY_SELF") => true,
        Some("PARTY_IDENTIFIED") => relationship.is_none(),
        Some("PARTY_RELATED") => relationship.is_some(),
        Some(_) => false,
    };
    if !agrees {
        return Err(FlatError::InvalidValue {
            path: "|_type".to_owned(),
            reason: "names another class than the keys beside it build".to_owned(),
        });
    }

    if class == Some("PARTY_SELF") {
        // RM `party_self.adoc`: it has an `external_ref` and nothing else.
        let beside = if node.attrs.contains_key("name") {
            Some("|name")
        } else if !identifiers.is_empty() {
            Some("/_identifier")
        } else {
            relationship.map(|_| "/relationship")
        };
        if let Some(key) = beside {
            return Err(FlatError::InvalidValue {
                path: key.to_owned(),
                reason: "has no place on a PARTY_SELF".to_owned(),
            });
        }
        let mut p = access::construct("PARTY_SELF")?;
        if let Some(ext) = external_ref(node, default_party_type)? {
            p.put("external_ref", o(ext))?;
        }
        return Ok(p);
    }

    identified_party(node, default_party_type, relationship, identifiers)
}

/// A `PARTY_IDENTIFIED`, or the `PARTY_RELATED` a `/relationship` child makes
/// it (master05 §§PARTY_IDENTIFIED, PARTY_RELATED).
fn identified_party(
    node: &SimNode,
    ref_type: &str,
    relationship: Option<&SimNode>,
    identifiers: Vec<Obj>,
) -> Result<Obj, FlatError> {
    let ty = if relationship.is_some() {
        "PARTY_RELATED"
    } else {
        "PARTY_IDENTIFIED"
    };
    let mut p = access::construct(ty)?;
    if let Some(name) = node.attrs.get("name") {
        p.put_datum("name", name)?;
    }
    if let Some(ext) = external_ref(node, ref_type)? {
        p.put("external_ref", o(ext))?;
    }
    for identifier in identifiers {
        p.push_obj("identifiers", identifier)?;
    }
    if let Some(r) = relationship {
        let rel = data_values::stated(r, "DV_CODED_TEXT", "/relationship")?;
        p.put("relationship", o(rel))?;
    }
    Ok(p)
}

/// Whether the master05 suffixes carry `party` whole with `default_party_type`
/// as its `external_ref.type`; master05 has no row for the reference type, so
/// another type is written as `|raw`.
pub(crate) fn ref_type_survives<'a, I: Instance<'a>>(party: I, default_party_type: &str) -> bool {
    at(party, &["external_ref", "type"])
        .and_then(Instance::as_str)
        .is_none_or(|ty| ty == default_party_type)
}

/// Whether the `ctx/composer_*` keys carry `composer` whole (master06
/// §Composer): a name and an `external_ref` of type `PERSON`, with no
/// identifiers and no relationship. Any other composer is written on its
/// master05 path, `<template>/composer` (§§PARTY_IDENTIFIED, PARTY_RELATED).
pub(crate) fn composer_fits_ctx<'a, I: Instance<'a>>(composer: I) -> bool {
    ref_type_survives(composer, "PERSON")
        && composer
            .members("identifiers")
            .is_none_or(|ids| ids.is_empty())
        && composer.attr("relationship").is_none()
}

/// Whether a party node carries what the `ctx/composer_*` keys cannot: an
/// identifier (`/_identifier:i`, master05 §PARTY_IDENTIFIED), a relationship
/// (master05 §PARTY_RELATED) or its class (`|_type`).
pub(crate) fn exceeds_ctx(node: &SimNode) -> bool {
    node.children.contains_key(IDENTIFIER_SEGMENT)
        || node.children.contains_key("relationship")
        || node.children.contains_key(RELATIONSHIP_TABLE_SEGMENT)
        || node.attrs.contains_key("_type")
}

/// Whether the inlined performer of `participation` survives the master05
/// suffixes, whose builder makes a PARTY_IDENTIFIED or PARTY_RELATED of it and
/// fills `PERSON` in as its reference type.
pub(crate) fn performer_survives<'a, I: Instance<'a>>(participation: I) -> bool {
    participation.attr("performer").is_none_or(|performer| {
        performer.rm_type() != Some("PARTY_SELF")
            && ref_type_survives(performer, PERFORMER_REF_TYPE)
    })
}

/// Whether the master05 §PARTICIPATION suffixes carry `participation` whole: a
/// plain `function`, no `time` ("Entries with a constrained participation `time`
/// interval require the canonical RM JSON form") and a `mode` whose text is the
/// rubric its code is read back by.
fn participation_survives<'a, I: Instance<'a>>(participation: I) -> bool {
    let mode = |steps: &[&str]| {
        participation
            .attr("mode")
            .and_then(|mode| at(mode, steps))
            .and_then(Instance::as_str)
    };
    let mode_reads_back = match (mode(&["value"]), mode(&["defining_code", "code_string"])) {
        (Some(value), Some(code)) => {
            openehr_term::bundle::openehr().rubric("participation_mode", code, "en") == Some(value)
        }
        _ => participation.attr("mode").is_none(),
    };
    performer_survives(participation)
        && !participation.is_present("time")
        && participation
            .attr("function")
            .is_none_or(emit::is_plain_text)
        && mode_reads_back
}

/// The `PARTY_REF.type` the performer builder fills in: a participation's
/// performer is a person (master05 §PARTICIPATION defines no reference-type row).
const PERFORMER_REF_TYPE: &str = "PERSON";

/// The `PARTY_REF` for a party sim node carrying an `|id` (master05
/// §PARTY_IDENTIFIED); a `|id_scheme` makes the id a `GENERIC_ID`, else a
/// `HIER_OBJECT_ID`.
fn external_ref(node: &SimNode, default_party_type: &str) -> Result<Option<Obj>, FlatError> {
    let Some(id) = node.text("id")? else {
        return Ok(None);
    };
    // master05 §PARTY_IDENTIFIED: `|id_namespace` is "required if id is set".
    let namespace = required(node, "id_namespace")?;
    let id_obj = match node.text("id_scheme")? {
        Some(scheme) => typed::make("GENERIC_ID", [("value", s(id)), ("scheme", s(scheme))])?,
        None => typed::hier_object_id(id, "|id")?,
    };
    typed::make(
        "PARTY_REF",
        [
            ("id", o(id_obj)),
            ("namespace", s(namespace)),
            ("type", s(default_party_type)),
        ],
    )
    .map(Some)
}

/// The `_identifier:i` DV_IDENTIFIER array on a PARTY node (master05
/// §PARTY_IDENTIFIED `/_identifier:i`).
fn build_party_identifiers(node: &SimNode) -> Result<Vec<Obj>, FlatError> {
    node.children
        .get(IDENTIFIER_SEGMENT)
        .map_or_else(Vec::new, |c| {
            c.occurrences
                .iter()
                .filter(|o| !o.is_empty())
                .map(build_identifier)
                .collect()
        })
        .into_iter()
        .collect()
}

// ── PARTICIPATION (master05 §PARTICIPATION) ───────────────────────────────────

/// PARTICIPATION → `|function`/`|mode`, the inlined performer
/// (`|name`/`|id`/`|id_scheme`/`|id_namespace`, `|identifiers_*:i`), and a
/// PARTY_RELATED `/relationship` child.
pub(super) fn emit_participation<'a, I: Instance<'a>>(p: I, out: &mut SimNode) {
    if !participation_survives(p)
        && let Some(raw) = p.to_raw()
    {
        out.raw = Some(raw);
        return;
    }
    if let Some(f) = at(p, &["function", "value"]).and_then(Instance::to_value) {
        out.attrs.insert(Cow::Borrowed("function"), f);
    }
    if let Some(m) = at(p, &["mode", "value"]).and_then(Instance::to_value) {
        out.attrs.insert(Cow::Borrowed("mode"), m);
    }
    if let Some(performer) = p.attr("performer") {
        emit_performer(performer, out);
    }
}

/// The inlined performer of a PARTICIPATION, with its identifiers as
/// `|identifiers_<field>:i` suffixes (master05 §PARTICIPATION).
fn emit_performer<'a, I: Instance<'a>>(performer: I, out: &mut SimNode) {
    if let Some(name) = performer.attr("name").and_then(Instance::to_value) {
        out.attrs.insert(Cow::Borrowed("name"), name);
    }
    for (steps, suffix) in [
        (&["external_ref", "id", "value"][..], "id"),
        (&["external_ref", "id", "scheme"][..], "id_scheme"),
        (&["external_ref", "namespace"][..], "id_namespace"),
    ] {
        if let Some(v) = at(performer, steps).and_then(Instance::to_value) {
            out.attrs.insert(Cow::Borrowed(suffix), v);
        }
    }
    for (i, id) in performer
        .members("identifiers")
        .into_iter()
        .flatten()
        .enumerate()
    {
        for (field, suffix) in [
            ("id", "identifiers_id"),
            ("issuer", "identifiers_issuer"),
            ("assigner", "identifiers_assigner"),
            ("type", "identifiers_type"),
        ] {
            if let Some(v) = id.attr(field).and_then(Instance::to_value) {
                out.attrs.insert(format!("{suffix}:{i}").into(), v);
            }
        }
    }
    if let Some(rel) = performer.attr("relationship") {
        emit::emit_leaf(
            rel,
            "DV_CODED_TEXT",
            None,
            out.occurrence_mut("relationship", None),
        );
    }
}

/// Build a PARTICIPATION: `function` (DV_TEXT), the inlined `performer`, and an
/// optional coded `mode` resolved against the openEHR `participation mode` group
/// (master05 §PARTICIPATION note "ValueSet openEHR participation mode group").
pub(super) fn build_participation(node: &SimNode) -> Result<Obj, FlatError> {
    let function = required(node, "function")?;
    let mut p = typed::make(
        "PARTICIPATION",
        [
            ("function", o(typed::dv_text(function)?)),
            ("performer", o(build_performer(node)?)),
        ],
    )?;
    if let Some(mode) = node.text("mode")? {
        p.put(
            "mode",
            o(super::coded_from_group("participation_mode", mode)
                .map_err(|e| e.under(|| "|mode".to_owned()))?),
        )?;
    }
    Ok(p)
}

/// The inlined performer PARTY of a PARTICIPATION (`PARTY_IDENTIFIED`, or
/// `PARTY_RELATED` when a `/relationship` child is present), including the
/// `|identifiers_*:i` performer identifiers.
fn build_performer(node: &SimNode) -> Result<Obj, FlatError> {
    let relationship = single(node, "relationship");
    let identifiers = build_inline_identifiers(node)?;
    // RM `participation.adoc` has `performer` 1..1, and master05 no key for a PARTY_SELF, so a
    // participation that names nobody is refused.
    let names_nobody = !node.attrs.contains_key("name")
        && !node.attrs.contains_key("id")
        && identifiers.is_empty()
        && relationship.is_none();
    if names_nobody {
        return Err(FlatError::MissingRequiredSuffix {
            key: "|name".to_owned(),
        });
    }
    identified_party(node, PERFORMER_REF_TYPE, relationship, identifiers)
}

/// Rebuild the performer `identifiers` from the inlined `|identifiers_<field>:i`
/// attrs, ordered by `i` (master05 §PARTICIPATION).
fn build_inline_identifiers(node: &SimNode) -> Result<Vec<Obj>, FlatError> {
    let mut by_index: BTreeMap<u32, Vec<(&str, &Value)>> = BTreeMap::new();
    for (key, value) in &node.attrs {
        let Some(rest) = key.strip_prefix("identifiers_") else {
            continue;
        };
        let Some((field, idx)) = rest.split_once(':') else {
            continue;
        };
        let Ok(idx) = idx.parse::<u32>() else {
            continue;
        };
        if !matches!(field, "id" | "issuer" | "assigner" | "type") {
            continue;
        }
        by_index.entry(idx).or_default().push((field, value));
    }
    by_index
        .into_iter()
        .map(|(i, fields)| identifier_from_fields(&fields, || format!("|identifiers_id:{i}")))
        .collect()
}

/// The single (index-0) occurrence of a sub-path child of a party node.
fn single<'a>(node: &'a SimNode, name: &str) -> Option<&'a SimNode> {
    node.children.get(name).and_then(|c| c.occurrences.first())
}

/// The PARTY_RELATED `relationship` child of a party node, under either
/// spelling master05 §PARTY_RELATED gives it.
///
/// # Errors
/// [`FlatError::InvalidValue`] for a document that uses both.
fn relationship_child(node: &SimNode) -> Result<Option<&SimNode>, FlatError> {
    match (
        single(node, "relationship"),
        single(node, RELATIONSHIP_TABLE_SEGMENT),
    ) {
        (Some(_), Some(_)) => Err(FlatError::InvalidValue {
            path: format!("/{RELATIONSHIP_TABLE_SEGMENT}"),
            reason: "stands beside /relationship: send one of them".to_owned(),
        }),
        (example, table) => Ok(example.or(table)),
    }
}

/// The master05 §PARTY_RELATED table spelling of the relationship sub-path,
/// read as an alias of `/relationship`.
pub(crate) const RELATIONSHIP_TABLE_SEGMENT: &str = "_relationship";

/// The party identifier family's segment (master05 `/_identifier:i`), consumed
/// only by [`build_party`]; an empty family must not become `identifiers: []`.
pub(crate) const IDENTIFIER_SEGMENT: &str = "_identifier";

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn canon(object: &Obj) -> Value {
        typed::canonical_of(&**object).unwrap()
    }

    fn node_of(attrs: &[(&str, Value)]) -> SimNode {
        let mut n = SimNode::default();
        for (k, v) in attrs {
            n.attrs.insert((*k).to_owned().into(), v.clone());
        }
        n
    }

    // master05 §DV_IDENTIFIER: `|id` (+ optional issuer/assigner/type) round-trip,
    // and the bare-input tolerance.
    #[test]
    fn identifier_roundtrip_and_bare_input() {
        let rm = json!({"_type": "DV_IDENTIFIER", "id": "A123", "issuer": "Issuer", "type": "Prescription"});
        let mut out = SimNode::default();
        emit_identifier(&rm, &mut out);
        assert_eq!(out.attrs.get("id"), Some(&json!("A123")));
        assert_eq!(out.attrs.get("type"), Some(&json!("Prescription")));

        let bare = node_of(&[("", json!("A123"))]);
        let dv = canon(&build_identifier(&bare).unwrap());
        assert_eq!(dv["id"], json!("A123"));
    }

    // master05 §PARTY_IDENTIFIED: `|name`/`|id`/`|id_scheme`/`|id_namespace` +
    // `_identifier:i` round-trip.
    #[test]
    fn party_identified_roundtrip() {
        let rm = json!({
            "_type": "PARTY_IDENTIFIED", "name": "Silvia Blake",
            "external_ref": {"_type": "PARTY_REF",
                "namespace": "EHR.NETWORK", "type": "PERSON",
                "id": {"_type": "GENERIC_ID", "value": "1234-5678", "scheme": "UUID"}},
            "identifiers": [{"_type": "DV_IDENTIFIER", "id": "122", "issuer": "issuer"}]
        });
        let mut out = SimNode::default();
        emit_party(&rm, &mut out);
        assert_eq!(out.attrs.get("name"), Some(&json!("Silvia Blake")));
        assert_eq!(out.attrs.get("id"), Some(&json!("1234-5678")));
        assert_eq!(out.attrs.get("id_scheme"), Some(&json!("UUID")));

        let built = canon(&build_party(&out, "PERSON").unwrap());
        assert_eq!(built["_type"], json!("PARTY_IDENTIFIED"));
        assert_eq!(built["name"], json!("Silvia Blake"));
        assert_eq!(built["external_ref"]["id"]["scheme"], json!("UUID"));
        assert_eq!(built["identifiers"][0]["id"], json!("122"));
    }

    // master05 §PARTY_SELF: `/subject|_type: PARTY_SELF` marks a PARTY_SELF.
    #[test]
    fn party_self_via_type_marker() {
        let node = node_of(&[
            ("_type", json!("PARTY_SELF")),
            ("id", json!("x")),
            ("id_namespace", json!("EHR")),
        ]);
        let built = canon(&build_party(&node, "PERSON").unwrap());
        assert_eq!(built["_type"], json!("PARTY_SELF"));
        assert_eq!(built["external_ref"]["id"]["value"], json!("x"));
    }

    // master05 §PARTICIPATION: inlined performer + `|identifiers_*:i`; the mode is
    // coded against the openEHR participation-mode group.
    #[test]
    fn participation_inlined_performer_and_identifiers() {
        let node = node_of(&[
            ("function", json!("requester")),
            ("mode", json!("face-to-face communication")),
            ("name", json!("Dr. Marcus Johnson")),
            ("id", json!("199")),
            ("id_namespace", json!("HOSPITAL-NS")),
            ("identifiers_id:0", json!("122")),
            ("identifiers_issuer:0", json!("issuer")),
        ]);
        let p = canon(&build_participation(&node).unwrap());
        assert_eq!(p["function"]["value"], json!("requester"));
        assert_eq!(p["performer"]["name"], json!("Dr. Marcus Johnson"));
        assert_eq!(p["performer"]["identifiers"][0]["id"], json!("122"));
        assert_eq!(p["mode"]["_type"], json!("DV_CODED_TEXT"));
        assert_eq!(p["mode"]["value"], json!("face-to-face communication"));
        // resolved to a real openEHR participation-mode code (not fabricated).
        assert!(p["mode"]["defining_code"]["code_string"].is_string());
    }

    // master05 §OBJECT_REF: `|id_scheme` accepted (spec example form).
    #[test]
    fn object_ref_builds_from_id_scheme() {
        let node = node_of(&[
            ("type", json!("GUIDELINE")),
            ("id", json!("3445")),
            ("id_scheme", json!("HOSPITAL-NS")),
            ("namespace", json!("HOSPITAL-NS")),
        ]);
        let o = canon(&build_object_ref(&node).unwrap());
        assert_eq!(o["type"], json!("GUIDELINE"));
        assert_eq!(o["id"]["value"], json!("3445"));
        assert_eq!(o["id"]["scheme"], json!("HOSPITAL-NS"));
        assert_eq!(o["namespace"], json!("HOSPITAL-NS"));
    }

    /// A party node carrying the relationship sub-path under `name`.
    fn party_with_relationship(segment: &str) -> SimNode {
        let mut node = node_of(&[("name", json!("Susan Doe"))]);
        let child = node.occurrence_mut(segment, None);
        child.attrs.insert(Cow::Borrowed("code"), json!("10"));
        child.attrs.insert(Cow::Borrowed("value"), json!("mother"));
        child.attrs.insert("terminology".into(), json!("openehr"));
        node
    }

    // master05 §PARTY_RELATED spells the sub-path `/_relationship` and
    // `/relationship`; both make the party a PARTY_RELATED.
    #[test]
    fn party_related_accepts_both_master05_relationship_spellings() {
        let example =
            canon(&build_party(&party_with_relationship("relationship"), "PERSON").unwrap());
        let table = canon(
            &build_party(
                &party_with_relationship(RELATIONSHIP_TABLE_SEGMENT),
                "PERSON",
            )
            .unwrap(),
        );
        assert_eq!(example["_type"], json!("PARTY_RELATED"));
        assert_eq!(
            table, example,
            "the `/_relationship` table spelling must build the same \
             PARTY_RELATED as the `/relationship` example spelling"
        );
        assert_eq!(table["relationship"]["defining_code"]["code_string"], "10");
    }

    // The emitted spelling stays the example one — the alias is input-only, so
    // an RM → FLAT → RM round-trip never starts producing `/_relationship`.
    #[test]
    fn party_related_emits_only_the_example_relationship_spelling() {
        let rm = json!({
            "_type": "PARTY_RELATED", "name": "Susan Doe",
            "relationship": {
                "_type": "DV_CODED_TEXT", "value": "mother",
                "defining_code": {"_type": "CODE_PHRASE",
                    "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "openehr"},
                    "code_string": "10"},
            },
        });
        let mut out = SimNode::default();
        emit_party(&rm, &mut out);
        assert!(
            out.children.contains_key("relationship"),
            "master05 §PARTY_RELATED example blocks: `/relationship` is emitted"
        );
        assert!(
            !out.children.contains_key(RELATIONSHIP_TABLE_SEGMENT),
            "the `/_relationship` table spelling is an INPUT alias only; \
             emitting it would change the wire: {:?}",
            out.children.keys().collect::<Vec<_>>()
        );
        let rebuilt = canon(&build_party(&out, "PERSON").unwrap());
        assert_eq!(rebuilt["_type"], json!("PARTY_RELATED"));
        assert_eq!(rebuilt["name"], json!("Susan Doe"));
        assert_eq!(rebuilt["relationship"]["value"], json!("mother"));
        assert_eq!(
            rebuilt["relationship"]["defining_code"]["code_string"],
            json!("10")
        );
    }

    // The party `_identifier:i` family has exactly one emission site, `emit_party`.
    #[test]
    fn party_identifiers_have_exactly_one_emission_site() {
        let rm = json!({
            "_type": "PARTY_IDENTIFIED", "name": "Silvia Blake",
            "identifiers": [{"_type": "DV_IDENTIFIER", "id": "122", "issuer": "issuer"}],
        });

        let mut from_party = SimNode::default();
        emit_party(&rm, &mut from_party);
        assert_eq!(
            from_party
                .child("_identifier")
                .and_then(|o| o.attrs.get("id")),
            Some(&json!("122")),
            "`emit_party` owns the `_identifier:i` family"
        );

        let mut from_rm_attrs = SimNode::default();
        emit::emit_rm_attrs(&rm, "PARTY_IDENTIFIED", &mut from_rm_attrs);
        assert!(
            !from_rm_attrs.children.contains_key("_identifier"),
            "the `_`-attribute dispatcher must NOT re-emit the party \
             `_identifier:i` family — `emit_party` already did: {:?}",
            from_rm_attrs.children.keys().collect::<Vec<_>>()
        );
    }
    // …and one consumption site, `build_party`: an all-empty family must not
    // become `identifiers: []` (RM `PARTY_IDENTIFIED` `Identifiers_valid`).
    #[test]
    fn an_all_empty_party_identifier_family_yields_no_identifiers_key() {
        let mut party = SimNode::default();
        party
            .attrs
            .insert(Cow::Borrowed("name"), json!("Silvia Blake"));
        // The parsers prune an all-empty family away, so the disagreement is
        // only reachable here — which is exactly why it needs a pin.
        let _ = party.occurrence_mut(IDENTIFIER_SEGMENT, Some(0));

        let built = canon(&build_party(&party, "PERSON").unwrap());
        assert_eq!(built["_type"], json!("PARTY_IDENTIFIED"));
        assert!(
            built.get("identifiers").is_none(),
            "an empty identifier family is absent, never `identifiers: []`: {built}"
        );

        // A non-empty family still lands, so the omission is about emptiness
        // and not about the segment being dropped.
        let mut with_id = SimNode::default();
        with_id
            .occurrence_mut(IDENTIFIER_SEGMENT, Some(0))
            .attrs
            .insert("id".into(), json!("122"));
        let built = canon(&build_party(&with_id, "PERSON").unwrap());
        assert_eq!(built["identifiers"][0]["id"], json!("122"));
    }
}
