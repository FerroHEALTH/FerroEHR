// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The `DATA_VALUE` leaf codecs and the reference-range families
//! (`simplified_formats/master05-rm_mapping.adoc` DV tables, DV_INTERVAL and
//! REFERENCE_RANGE). `DV_IDENTIFIER` lives in [`super::parties`].

#![expect(
    clippy::disallowed_types,
    reason = "a datum of the simplified wire is a JSON scalar (ITS-REST Simplified Formats); \
              the builders read it into typed RM and the emitters write it (#1694, #6003)"
)]

use openehr_rm::v1_2::access;
use openehr_rm::v1_2::access::{RmObject, RmValue};
use openehr_rm::v1_2::typing::{RmType, base_name};
use serde_json::{Value, json};

use super::{code_phrase_obj, family, parties, wt_coded_value, wt_terminology};
use crate::flat::error::FlatError;
use crate::flat::sim::SimNode;
use crate::flat::sim::flat::DEPRECATED_UNITS_SUFFIX;
use crate::flat::typed::{self, Build, Obj, o, s};
use crate::flat::webtemplate::model::WebTemplateNode;

/// The `DV_ORDERED` concrete leaf types that carry `_normal_range` /
/// `_other_reference_ranges` (master05 per-type tables).
pub(super) const DV_ORDERED: &[&str] = &[
    "DV_QUANTITY",
    "DV_COUNT",
    "DV_PROPORTION",
    "DV_DURATION",
    "DV_DATE",
    "DV_DATE_TIME",
    "DV_TIME",
    "DV_ORDINAL",
    "DV_SCALE",
];

// ── sim → RM ────────────────────────────────────────────────────────────────

/// Build the RM leaf for `node` (see [`super::build_leaf`]). `Ok(None)` when
/// the present datum parts do not form a value of `rm_type`.
///
/// # Errors
/// [`FlatError::Rm`] for a datum the RM attribute refuses.
pub(super) fn build_leaf(
    node: &SimNode,
    rm_type: &str,
    wt_node: Option<&WebTemplateNode>,
) -> Result<Option<Obj>, FlatError> {
    let Some(mut value) = build_datum(node, rm_type, wt_node)? else {
        return Ok(None);
    };
    attach_value_internal(&mut *value, base_name(rm_type), node)?;
    Ok(Some(value))
}

/// The `rm_type` value a document gives at `node`, whose key is `key`.
///
/// # Errors
/// [`FlatError::InvalidValue`] when its parts form none, so that what was given
/// is never passed over, and the refusals of [`build_leaf`], each below `key`.
pub(super) fn stated(node: &SimNode, rm_type: &str, key: &str) -> Result<Obj, FlatError> {
    build_leaf(node, rm_type, None)
        .map_err(|e| e.under(|| key.to_owned()))?
        .ok_or_else(|| FlatError::InvalidValue {
            path: key.to_owned(),
            reason: format!("the datum parts do not form a valid {rm_type}"),
        })
}

/// Build the value of `node` from its suffixes alone, without its `_`
/// families. `Ok(None)` as for [`build_leaf`].
///
/// # Errors
/// [`FlatError::Rm`] for a datum the RM attribute refuses.
pub(super) fn build_datum(
    node: &SimNode,
    rm_type: &str,
    wt_node: Option<&WebTemplateNode>,
) -> Result<Option<Obj>, FlatError> {
    let base = base_name(rm_type);
    if let Some(value) = build_core(base, rm_type, node, wt_node)? {
        return Ok(Some(value));
    }
    match infer_type(node).filter(|t| *t != base) {
        Some(t) => build_core(t, t, node, wt_node),
        None => Ok(None),
    }
}

/// Build the value-internal families onto an already-built core value, for a
/// leaf no template walk reaches. The walk applies a template leaf's `_`
/// children itself, through [`super::structures::build_rm_attr`], so a value
/// takes its families from one of the two (#8024).
pub(super) fn attach_value_internal(
    map: &mut dyn RmObject,
    base: &str,
    node: &SimNode,
) -> Result<(), FlatError> {
    if is_text_family(base) {
        attach_text_internal(map, node)?;
    }
    if base == "DV_PARSABLE" || base == "DV_MULTIMEDIA" {
        put_code_phrase(map, node, "_charset", "charset")?;
        put_code_phrase(map, node, "_language", "language")?;
    }
    if base == "DV_MULTIMEDIA"
        && let Some(t) = single(node, "_thumbnail")
    {
        map.put("thumbnail", o(stated(t, "DV_MULTIMEDIA", "/_thumbnail")?))?;
    }
    if DV_ORDERED.contains(&base) {
        attach_ordered_internal(map, base, node)?;
    }
    Ok(())
}

/// The text-family value-internal families: `language`, `encoding` and the
/// `_mapping:i` list.
fn attach_text_internal(map: &mut dyn RmObject, node: &SimNode) -> Result<(), FlatError> {
    put_code_phrase(map, node, "_language", "language")?;
    put_code_phrase(map, node, "_encoding", "encoding")?;
    for mapping in build_indexed(node, "_mapping", build_term_mapping)? {
        map.push_obj("mappings", mapping)?;
    }
    Ok(())
}

/// The DV_ORDERED value-internal families: the normal range, the other
/// reference ranges, and (temporal types only) the accuracy duration.
fn attach_ordered_internal(
    map: &mut dyn RmObject,
    base: &str,
    node: &SimNode,
) -> Result<(), FlatError> {
    if let Some(child) = single(node, "_normal_range") {
        map.put(
            "normal_range",
            o(build_interval(child, base, "/_normal_range")?),
        )?;
    }
    for range in build_indexed(node, "_other_reference_ranges", |n| {
        build_reference_range(n, base, "/_other_reference_ranges")
    })? {
        map.push_obj("other_reference_ranges", range)?;
    }
    if matches!(base, "DV_DATE" | "DV_DATE_TIME" | "DV_TIME")
        && let Some(acc) = single(node, "_accuracy").and_then(SimNode::bare)
    {
        map.put("accuracy", o(duration(acc)?))?;
    }
    Ok(())
}

/// A `DV_DURATION` whose value is the client's datum.
///
/// # Errors
/// [`FlatError::Rm`] for a datum that is no string.
pub(super) fn duration(value: &Value) -> Result<Obj, FlatError> {
    let mut d = access::construct("DV_DURATION")?;
    d.put_datum("value", value)?;
    Ok(d)
}

/// The CODE_PHRASE the single `_`-family child `family` of `node` builds,
/// written into `attr`.
fn put_code_phrase(
    map: &mut dyn RmObject,
    node: &SimNode,
    family: &str,
    attr: &str,
) -> Result<(), FlatError> {
    match single(node, family)
        .map(|n| stated(n, "CODE_PHRASE", &format!("/{family}")))
        .transpose()?
    {
        Some(cp) => map.put(attr, o(cp)),
        None => Ok(()),
    }
}

fn is_text_family(base: &str) -> bool {
    matches!(base, "DV_TEXT" | "DV_PARAGRAPH" | "DV_CODED_TEXT")
}

/// The single (index-0) occurrence of a `_`-family child, if present.
fn single<'a>(node: &'a SimNode, name: &str) -> Option<&'a SimNode> {
    node.children.get(name).and_then(|c| c.occurrences.first())
}

/// Build a `Vec` from every occurrence of the indexed `_`-family child `name`,
/// in occurrence order (skipping interior placeholder holes).
fn build_indexed<F>(node: &SimNode, name: &str, f: F) -> Result<Vec<Obj>, FlatError>
where
    F: Fn(&SimNode) -> Result<Obj, FlatError>,
{
    let Some(child) = family(node, name) else {
        return Ok(Vec::new());
    };
    child
        .occurrences
        .iter()
        .filter(|occ| !occ.is_empty())
        .map(f)
        .collect()
}

/// Infer a leaf's concrete type from the distinctive suffixes present, when the
/// declared slot type built nothing (Better emits no `_type`, so a choice
/// alternative whose concrete type differs from the constraint is recovered).
fn infer_type(node: &SimNode) -> Option<&'static str> {
    let has = |s: &str| node.attrs.contains_key(s);
    if has("magnitude") {
        Some("DV_QUANTITY")
    } else if has("numerator") {
        Some("DV_PROPORTION")
    } else if has("ordinal") {
        Some("DV_ORDINAL")
    } else if has("scale") {
        Some("DV_SCALE")
    } else if has("mediatype") {
        Some("DV_MULTIMEDIA")
    } else if has("id") {
        Some("DV_IDENTIFIER")
    } else if has("formalism") {
        Some("DV_PARSABLE")
    } else if has("code") {
        Some("DV_CODED_TEXT")
    } else {
        None
    }
}

#[expect(
    clippy::match_same_arms,
    reason = "arms are kept explicit per RM type so each mapping stays readable next to its type name"
)]
fn build_core(
    base: &str,
    rm_type: &str,
    node: &SimNode,
    wt: Option<&WebTemplateNode>,
) -> Result<Option<Obj>, FlatError> {
    match base {
        "DV_TEXT" | "DV_PARAGRAPH" => build_text(node, base),
        "DV_CODED_TEXT" => build_coded_text(node, base, wt),
        "CODE_PHRASE" => build_code_phrase(node, wt),
        "DV_QUANTITY" => build_quantity(node),
        "DV_COUNT" => build_count(node),
        "DV_PROPORTION" => build_proportion(node),
        "DV_ORDINAL" => build_ordinal(node, "DV_ORDINAL", "ordinal", wt),
        "DV_SCALE" => build_ordinal(node, "DV_SCALE", "scale", wt),
        "DV_BOOLEAN" => from_bare(node, "DV_BOOLEAN", "value"),
        "DV_DURATION" => build_amount_temporal(node, base, true),
        "DV_DATE_TIME" | "DV_DATE" | "DV_TIME" => build_amount_temporal(node, base, false),
        "DV_URI" | "DV_EHR_URI" => from_bare(node, base, "value"),
        "DV_IDENTIFIER" => parties::build_identifier(node).map(Some),
        // master05 PARTY_PROXY tables; `PERSON` is the `PARTY_REF.type` for an `|id`
        // with no explicit type, since master05 has no row for it.
        "PARTY_PROXY" | "PARTY_SELF" | "PARTY_IDENTIFIED" | "PARTY_RELATED" => {
            parties::build_party(node, "PERSON").map(Some)
        }
        "DV_MULTIMEDIA" => build_multimedia(node),
        "DV_PARSABLE" => build_parsable(node),
        "DV_INTERVAL" => build_interval(node, &interval_limit(rm_type), "").map(Some),
        _ => from_bare(node, base, "value"),
    }
}

/// The class of the `T` of a generic slot type (`DV_INTERVAL<DV_QUANTITY>` →
/// `DV_QUANTITY`), `DV_QUANTITY` for a slot type that names none.
pub(super) fn interval_limit(rm_type: &str) -> String {
    // NOTE: a slot type that is no generic RM type name (RM class tables) has no argument.
    let parsed = rm_type.parse::<RmType>().ok();
    let limit = parsed.as_ref().and_then(|t| t.params().first());
    limit.map_or_else(|| "DV_QUANTITY".to_owned(), |t| t.name().to_owned())
}

fn attr<'a>(node: &'a SimNode, key: &str) -> Option<&'a Value> {
    node.attrs.get(key)
}

/// The `|code` datum of `node` and its text, empty for a code that is no
/// string (the value-set check refuses it).
fn code_attr(node: &SimNode) -> Option<(&Value, &str)> {
    let code = node.attrs.get("code")?;
    Some((code, code.as_str().unwrap_or_default()))
}

/// Write each present suffix of `node` into its attribute of `o`.
fn put_suffixes(
    o: &mut dyn RmObject,
    node: &SimNode,
    pairs: &[(&str, &str)],
) -> Result<(), FlatError> {
    for (suffix, field) in pairs {
        if let Some(v) = attr(node, suffix) {
            o.put_datum(field, v)?;
        }
    }
    Ok(())
}

fn build_text(node: &SimNode, ty: &str) -> Result<Option<Obj>, FlatError> {
    let Some(value) = node.bare().or_else(|| attr(node, "value")) else {
        return Ok(None);
    };
    let mut o = access::construct(ty)?;
    o.put_datum("value", value)?;
    put_suffixes(&mut *o, node, &[("formatting", "formatting")])?;
    Ok(Some(o))
}

/// master05 §DV_CODED_TEXT; a local or openehr code takes its rubric and
/// terminology from the web-template input list when the suffixes are omitted.
fn build_coded_text(
    node: &SimNode,
    ty: &str,
    wt: Option<&WebTemplateNode>,
) -> Result<Option<Obj>, FlatError> {
    let Some((code, code_str)) = code_attr(node) else {
        return Ok(None);
    };
    // master05 §DV_CODED_TEXT: `|value` and `|terminology` are "only required for external
    // terminologies". A code of the template is none, nor is an at-code; any other names its own.
    let external = wt_coded_value(wt, code_str).is_none() && !code_str.starts_with("at");
    if wt.is_none() && attr(node, "value").is_none() {
        return Err(missing("value"));
    }
    let terminology = match node.text("terminology")?.or_else(|| wt_terminology(wt)) {
        Some(terminology) => terminology,
        // Without a `|value` either, the value set check names the code's key.
        None if external && attr(node, "value").is_some() => return Err(missing("terminology")),
        None => "local",
    };
    let mut o = access::construct(ty)?;
    match attr(node, "value") {
        Some(value) => o.put_datum("value", value)?,
        None => {
            if let Some(label) = wt_coded_value(wt, code_str).and_then(|cv| cv.label.as_deref()) {
                o.put("value", s(label))?;
            }
        }
    }
    o.put(
        "defining_code",
        typed::o(code_phrase_obj(
            code,
            terminology,
            attr(node, "preferred_term"),
        )?),
    )?;
    put_suffixes(&mut *o, node, &[("formatting", "formatting")])?;
    Ok(Some(o))
}

/// The refusal of a value without its required `suffix`.
fn missing(suffix: &str) -> FlatError {
    FlatError::MissingRequiredSuffix {
        key: format!("|{suffix}"),
    }
}

/// master05 §CODE_PHRASE, whose `|terminology` is `Required: yes`; a template
/// that binds one supplies it.
fn build_code_phrase(
    node: &SimNode,
    wt: Option<&WebTemplateNode>,
) -> Result<Option<Obj>, FlatError> {
    let Some(code) = attr(node, "code") else {
        return Ok(None);
    };
    let terminology = node
        .text("terminology")?
        .or_else(|| wt_terminology(wt))
        .ok_or_else(|| missing("terminology"))?;
    code_phrase_obj(code, terminology, attr(node, "preferred_term")).map(Some)
}

/// Apply the shared amount/ordered reverse extras (master05 note): rebuild
/// `normal_status` as a CODE_PHRASE in the implicit `openehr_normal_statuses`
/// terminology.
fn apply_amount_extras(
    o: &mut dyn RmObject,
    node: &SimNode,
    with_accuracy: bool,
) -> Result<(), FlatError> {
    put_suffixes(o, node, &[("magnitude_status", "magnitude_status")])?;
    if with_accuracy {
        put_suffixes(
            o,
            node,
            &[
                ("accuracy", "accuracy"),
                ("accuracy_is_percent", "accuracy_is_percent"),
            ],
        )?;
    }
    if let Some(code) = node.text("normal_status")? {
        o.put(
            "normal_status",
            typed::o(typed::code_phrase("openehr_normal_statuses", code)?),
        )?;
    }
    Ok(())
}

fn build_quantity(node: &SimNode) -> Result<Option<Obj>, FlatError> {
    let Some(magnitude) = attr(node, "magnitude") else {
        return Ok(None);
    };
    let mut o = access::construct("DV_QUANTITY")?;
    o.put_datum("magnitude", magnitude)?;
    // NOTE: ITS-REST master05 §DV_QUANTITY: `|unit` is a deprecated alias a server MUST accept.
    if let Some(units) = attr(node, "units").or_else(|| attr(node, DEPRECATED_UNITS_SUFFIX)) {
        o.put_datum("units", units)?;
    }
    put_suffixes(
        &mut *o,
        node,
        &[
            ("precision", "precision"),
            ("units_system", "units_system"),
            ("units_display_name", "units_display_name"),
        ],
    )?;
    apply_amount_extras(&mut *o, node, true)?;
    Ok(Some(o))
}

fn build_count(node: &SimNode) -> Result<Option<Obj>, FlatError> {
    let Some(mut o) = from_bare(node, "DV_COUNT", "magnitude")? else {
        return Ok(None);
    };
    apply_amount_extras(&mut *o, node, true)?;
    Ok(Some(o))
}

fn build_proportion(node: &SimNode) -> Result<Option<Obj>, FlatError> {
    let Some(numerator) = attr(node, "numerator") else {
        return Ok(None);
    };
    let mut o = access::construct("DV_PROPORTION")?;
    o.put_datum("numerator", numerator)?;
    put_suffixes(
        &mut *o,
        node,
        &[
            ("denominator", "denominator"),
            ("type", "type"),
            ("precision", "precision"),
        ],
    )?;
    // The bare value is the computed magnitude ("calculated on output"); it is
    // derived from numerator/denominator, so it is not stored back.
    apply_amount_extras(&mut *o, node, true)?;
    Ok(Some(o))
}

/// The suffix of the number an ordinal or scale value of class `base` lacks:
/// `node` names it by its `|code` alone, and neither the document nor the
/// template says which number the code stands for (master05 §DV_ORDINAL, "may
/// be left out if symbol is defined in template"). `None` for any other class
/// and for a node that holds the parts of another one.
pub(super) fn missing_number(
    node: &SimNode,
    base: &str,
    wt: Option<&WebTemplateNode>,
) -> Option<&'static str> {
    let suffix = match base {
        "DV_ORDINAL" => "ordinal",
        "DV_SCALE" => "scale",
        _ => return None,
    };
    let (_, code) = code_attr(node)?;
    let known = wt_coded_value(wt, code).is_some_and(|cv| {
        if base == "DV_SCALE" {
            cv.scale.is_some()
        } else {
            cv.ordinal.is_some()
        }
    });
    (!known && attr(node, suffix).is_none() && infer_type(node) == Some("DV_CODED_TEXT"))
        .then_some(suffix)
}

/// master05 §§DV_ORDINAL, DV_SCALE. `|value`/`|ordinal`(`|scale`) may be omitted
/// when the symbol is defined in the template — resolved from the web-template
/// coded value for `|code`.
fn build_ordinal(
    node: &SimNode,
    ty: &str,
    numeric_suffix: &str,
    wt: Option<&WebTemplateNode>,
) -> Result<Option<Obj>, FlatError> {
    let Some((code, code_str)) = code_attr(node) else {
        return Ok(None);
    };
    let template = wt_coded_value(wt, code_str);
    let Some(numeric) = attr(node, numeric_suffix).cloned().or_else(|| {
        template.and_then(|cv| match ty {
            "DV_SCALE" => cv.scale.map(|s| json!(s)),
            _ => cv.ordinal.map(|o| json!(o)),
        })
    }) else {
        return Ok(None);
    };
    // master05 §DV_ORDINAL has no `|terminology` row: a code is one of the template's.
    let terminology = node
        .text("terminology")?
        .or_else(|| wt_terminology(wt))
        .unwrap_or("local");
    let mut symbol = access::construct("DV_CODED_TEXT")?;
    match attr(node, "value") {
        Some(value) => symbol.put_datum("value", value)?,
        None => {
            if let Some(label) = template.and_then(|cv| cv.label.as_deref()) {
                symbol.put("value", s(label))?;
            }
        }
    }
    symbol.put(
        "defining_code",
        o(code_phrase_obj(code, terminology, None)?),
    )?;
    let mut o = access::construct(ty)?;
    o.put_datum("value", &numeric)?;
    o.put("symbol", typed::o(symbol))?;
    Ok(Some(o))
}

/// A temporal leaf (`DV_DATE`/`DV_DATE_TIME`/`DV_TIME`) or `DV_DURATION`: bare
/// value + the amount/ordered extras (master05 §§DV_DATE/DATE_TIME/TIME/DURATION).
fn build_amount_temporal(
    node: &SimNode,
    ty: &str,
    with_accuracy: bool,
) -> Result<Option<Obj>, FlatError> {
    let Some(mut o) = from_bare(node, ty, "value")? else {
        return Ok(None);
    };
    apply_amount_extras(&mut *o, node, with_accuracy)?;
    Ok(Some(o))
}

/// master05 §DV_MULTIMEDIA: bare = `uri`; `media_type` + `size` are RM-mandatory
/// and `Required: yes`, so one the document leaves out is refused by its key.
fn build_multimedia(node: &SimNode) -> Result<Option<Obj>, FlatError> {
    let mut o = access::construct("DV_MULTIMEDIA")?;
    if let Some(uri) = node.bare() {
        let mut dv_uri = access::construct("DV_URI")?;
        dv_uri.put_datum("value", uri)?;
        o.put("uri", typed::o(dv_uri))?;
    }
    if let Some(mt) = attr(node, "mediatype") {
        o.put(
            "media_type",
            typed::o(code_phrase_obj(mt, "IANA_media-types", None)?),
        )?;
    } else {
        return Err(missing("mediatype"));
    }
    put_suffixes(&mut *o, node, &[("alternatetext", "alternate_text")])?;
    if let Some(ca) = node.text("compression_algorithm")? {
        o.put(
            "compression_algorithm",
            typed::o(typed::code_phrase("openehr_compression_algorithms", ca)?),
        )?;
    }
    put_suffixes(&mut *o, node, &[("integrity_check", "integrity_check")])?;
    if let Some(ica) = node.text("integrity_check_algorithm")? {
        o.put(
            "integrity_check_algorithm",
            typed::o(typed::code_phrase(
                "openehr_integrity_check_algorithms",
                ica,
            )?),
        )?;
    }
    if let Some(d) = attr(node, "data") {
        o.put_datum("data", d)?;
    }
    o.put_datum("size", attr(node, "size").ok_or_else(|| missing("size"))?)?;
    Ok(Some(o))
}

fn build_parsable(node: &SimNode) -> Result<Option<Obj>, FlatError> {
    let Some(value) = node.bare().or_else(|| attr(node, "value")) else {
        return Ok(None);
    };
    let mut o = access::construct("DV_PARSABLE")?;
    o.put_datum("value", value)?;
    // master05 §DV_PARSABLE: `Required: Yes`, and how to read the value is the sender's to say.
    o.put_datum(
        "formalism",
        attr(node, "formalism").ok_or_else(|| missing("formalism"))?,
    )?;
    Ok(Some(o))
}

/// A `ty` whose `attr` is the bare datum of `node`; `None` without one.
fn from_bare(node: &SimNode, ty: &str, attr: &str) -> Result<Option<Obj>, FlatError> {
    let Some(value) = node.bare() else {
        return Ok(None);
    };
    let mut o = access::construct(ty)?;
    o.put_datum(attr, value)?;
    Ok(Some(o))
}

/// master05 §TERM_MAPPING. `pub(super)` — reused by [`super::structures`] for the
/// `_mapping:i` family via [`build_indexed`].
pub(super) fn build_term_mapping(node: &SimNode) -> Result<Obj, FlatError> {
    let mut o = access::construct("TERM_MAPPING")?;
    // master05 §TERM_MAPPING: `|match` is `Required: yes`, and RM `term_mapping.adoc` has `?` for a
    // match nobody knows, so none is assumed.
    let Some(relation) = attr(node, "match") else {
        return Err(FlatError::MissingRequiredSuffix {
            key: "|match".to_owned(),
        });
    };
    o.put_datum("match", relation)?;
    put_code_phrase(&mut *o, node, "target", "target")?;
    if let Some(p) = single(node, "purpose") {
        o.put("purpose", typed::o(stated(p, "DV_CODED_TEXT", "/purpose")?))?;
    }
    Ok(o)
}

/// master05 §DV_INTERVAL: `/lower`, `/upper` (of type `t`) + the boundary flags
/// ([`complete_flags`]). `pub(super)` — reused by the
/// `_normal_range` family in [`super::structures`].
///
/// # Errors
/// [`FlatError::MissingRequiredSuffix`] for an ordinal or scale limit whose
/// number is not given ([`missing_number`]), and [`SimNode::flag`]'s refusal of
/// a flag that is no boolean, each key under `path`.
pub(super) fn build_interval(node: &SimNode, t: &str, path: &str) -> Result<Obj, FlatError> {
    let mut iv = access::construct("DV_INTERVAL")?;
    for bound in ["lower", "upper"] {
        let Some(n) = single(node, bound) else {
            continue;
        };
        if let Some(suffix) = missing_number(n, t, None) {
            return Err(FlatError::MissingRequiredSuffix {
                key: format!("{path}/{bound}|{suffix}"),
            });
        }
        iv.put(bound, o(stated(n, t, &format!("{path}/{bound}"))?))?;
    }
    for name in [
        "lower_unbounded",
        "upper_unbounded",
        "lower_included",
        "upper_included",
    ] {
        if let Some(flag) = node.flag(name).map_err(|e| e.under(|| path.to_owned()))? {
            iv.put(name, RmValue::Boolean(flag))?;
        }
    }
    complete_flags(&mut *iv)?;
    Ok(iv)
}

/// Sets each boundary flag of `interval` the document leaves out: a side with a
/// limit is bounded and includes it (master05 §DV_INTERVAL), and a side without
/// one is unbounded, which excludes a limit (BASE `interval.adoc`).
///
/// NOTE: master05 gives `|lower_unbounded` the default `false` and does not say what a side without a limit is then: our own design reads it as unbounded, in a value and in a range alike (#8201).
///
/// # Errors
/// [`FlatError::Rm`], never for this class.
pub(crate) fn complete_flags(interval: &mut dyn RmObject) -> Result<(), FlatError> {
    for (limit, unbounded, included) in [
        ("lower", "lower_unbounded", "lower_included"),
        ("upper", "upper_unbounded", "upper_included"),
    ] {
        let limited = interval.is_set(limit);
        interval.or_put(unbounded, || Ok(RmValue::Boolean(!limited)))?;
        interval.or_put(included, || Ok(RmValue::Boolean(limited)))?;
    }
    Ok(())
}

/// master05 §REFERENCE_RANGE: a `range` (DV_INTERVAL`<T>`) + a `meaning` (DV_TEXT,
/// or DV_CODED_TEXT when coded).
///
/// `pub(super)`, reused for the `_other_reference_ranges:i` family in [`super::structures`].
///
/// # Errors
/// As [`build_interval`], and [`FlatError::MissingRequiredSuffix`] without a
/// `/meaning`.
pub(super) fn build_reference_range(node: &SimNode, t: &str, path: &str) -> Result<Obj, FlatError> {
    let range = build_interval(node, t, path)?;
    // master05 §REFERENCE_RANGE: `/meaning` is `Required: yes`.
    let missing = || FlatError::MissingRequiredSuffix {
        key: "/meaning".to_owned(),
    };
    let given = single(node, "meaning").ok_or_else(missing)?;
    let meaning_type = if given.attrs.contains_key("code") {
        "DV_CODED_TEXT"
    } else {
        "DV_TEXT"
    };
    let meaning = stated(given, meaning_type, "/meaning")?;
    typed::make(
        "REFERENCE_RANGE",
        [("meaning", o(meaning)), ("range", o(range))],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flat::map::emit::{emit_interval, emit_leaf};
    use serde_json::json;

    fn canon(object: &Obj) -> Value {
        typed::canonical_of(&**object).unwrap()
    }

    fn leaf(pairs: &[(&str, Value)]) -> SimNode {
        let mut n = SimNode::default();
        for (k, v) in pairs {
            n.attrs.insert((*k).to_owned().into(), v.clone());
        }
        n
    }

    // ITS-REST master05 §DV_QUANTITY: the writer gives `|units` and every amount extra.
    #[test]
    fn quantity_emits_units_and_extras() {
        let dv = json!({
            "_type": "DV_QUANTITY", "magnitude": 65.9, "units": "unit",
            "precision": 1, "magnitude_status": "~", "accuracy": 50.5,
            "accuracy_is_percent": true, "units_system": "UCUM",
            "units_display_name": "unit name",
            "normal_status": {"_type": "CODE_PHRASE",
                "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "openehr_normal_statuses"},
                "code_string": "N"}
        });
        let mut out = SimNode::default();
        emit_leaf(&dv, "DV_QUANTITY", None, &mut out);
        assert_eq!(out.attrs.get("magnitude"), Some(&json!(65.9)));
        assert_eq!(out.attrs.get("units"), Some(&json!("unit")));
        assert_eq!(
            out.attrs.get("unit"),
            None,
            "the deprecated alias is never written"
        );
        assert_eq!(out.attrs.get("precision"), Some(&json!(1)));
        assert_eq!(out.attrs.get("units_system"), Some(&json!("UCUM")));
        assert_eq!(
            out.attrs.get("units_display_name"),
            Some(&json!("unit name"))
        );
        assert_eq!(out.attrs.get("normal_status"), Some(&json!("N")));
    }

    // ITS-REST master05 §DV_QUANTITY: `|units` and the RM 1.2.0 fields read back.
    #[test]
    fn quantity_reads_units_and_extras() {
        let node = leaf(&[
            ("magnitude", json!(65.9)),
            ("units", json!("unit")),
            ("precision", json!(1)),
            ("units_system", json!("UCUM")),
            ("units_display_name", json!("unit name")),
            ("accuracy", json!(50.5)),
        ]);
        let rm = canon(&build_leaf(&node, "DV_QUANTITY", None).unwrap().unwrap());
        assert_eq!(rm["units"], json!("unit"));
        assert_eq!(rm["precision"], json!(1));
        assert_eq!(rm["units_system"], json!("UCUM"));
        assert_eq!(rm["units_display_name"], json!("unit name"));
    }

    // ITS-REST master05 §DV_QUANTITY: "servers MUST accept" the deprecated `|unit` on input.
    #[test]
    fn quantity_reads_the_deprecated_unit_alias() {
        let node = leaf(&[("magnitude", json!(65.9)), ("unit", json!("unit"))]);
        let rm = canon(&build_leaf(&node, "DV_QUANTITY", None).unwrap().unwrap());
        assert_eq!(rm["units"], json!("unit"));
    }

    // ITS-REST master05 §DV_QUANTITY: the implied terminology of `|normal_status`.
    #[test]
    fn quantity_normal_status_reads_in_openehr_normal_statuses() {
        let node = leaf(&[
            ("magnitude", json!(65.9)),
            ("units", json!("unit")),
            ("normal_status", json!("N")),
        ]);
        let rm = canon(&build_leaf(&node, "DV_QUANTITY", None).unwrap().unwrap());
        assert_eq!(rm["normal_status"]["code_string"], json!("N"));
        assert_eq!(
            rm["normal_status"]["terminology_id"]["value"],
            json!("openehr_normal_statuses")
        );
    }

    // master05 §DV_COUNT: bare integer = magnitude; numbers keep JSON type.
    #[test]
    fn count_bare_integer() {
        let mut out = SimNode::default();
        emit_leaf(
            &json!({"_type": "DV_COUNT", "magnitude": 7}),
            "DV_COUNT",
            None,
            &mut out,
        );
        assert_eq!(out.bare(), Some(&json!(7)));
        let node = leaf(&[("", json!(7))]);
        let rm = canon(&build_leaf(&node, "DV_COUNT", None).unwrap().unwrap());
        assert_eq!(rm["magnitude"], json!(7));
        assert!(rm["magnitude"].is_i64());
    }

    // master05 §DV_PROPORTION: the bare magnitude is calculated on output.
    #[test]
    fn proportion_computed_magnitude() {
        let dv = json!({"_type": "DV_PROPORTION", "numerator": 20.5,
            "denominator": 12.4, "type": 0, "precision": 1});
        let mut out = SimNode::default();
        emit_leaf(&dv, "DV_PROPORTION", None, &mut out);
        assert_eq!(out.attrs.get("numerator"), Some(&json!(20.5)));
        let mag = out.bare().and_then(Value::as_f64).unwrap();
        assert!((mag - 20.5 / 12.4).abs() < 1e-9);
    }

    // master05 §DV_CODED_TEXT: `|code` resolves `|value`/`|terminology` from the
    // template list when omitted.
    #[test]
    fn coded_text_defaults_value_from_template() {
        use crate::flat::webtemplate::model::{WebTemplateInput, WebTemplateInputType};
        let mut input = WebTemplateInput::new(WebTemplateInputType::CodedText, Some("code"));
        input
            .list
            .push(crate::flat::webtemplate::model::WebTemplateCodedValue::new(
                "at0006",
                Some("Term One".to_owned()),
            ));
        input.terminology = Some("local".to_owned());
        let mut wt = WebTemplateNode::new("DV_CODED_TEXT".to_owned(), String::new());
        wt.inputs.push(input);
        let node = leaf(&[("code", json!("at0006"))]);
        let rm = canon(
            &build_leaf(&node, "DV_CODED_TEXT", Some(&wt))
                .unwrap()
                .unwrap(),
        );
        assert_eq!(rm["value"], json!("Term One"));
        assert_eq!(rm["defining_code"]["code_string"], json!("at0006"));
        assert_eq!(
            rm["defining_code"]["terminology_id"]["value"],
            json!("local")
        );
    }

    // master05 §DV_ORDINAL: `|ordinal`/`|value` default from the template symbol.
    #[test]
    fn ordinal_defaults_from_template() {
        use crate::flat::webtemplate::model::{WebTemplateInput, WebTemplateInputType};
        let mut cv = crate::flat::webtemplate::model::WebTemplateCodedValue::new(
            "at0015",
            Some("value1".to_owned()),
        );
        cv.ordinal = Some(1);
        let mut input = WebTemplateInput::new(WebTemplateInputType::CodedText, Some("code"));
        input.list.push(cv);
        let mut wt = WebTemplateNode::new("DV_ORDINAL".to_owned(), String::new());
        wt.inputs.push(input);
        let node = leaf(&[("code", json!("at0015"))]);
        let rm = canon(&build_leaf(&node, "DV_ORDINAL", Some(&wt)).unwrap().unwrap());
        assert_eq!(rm["value"], json!(1));
        assert_eq!(rm["symbol"]["value"], json!("value1"));
        assert_eq!(
            rm["symbol"]["defining_code"]["code_string"],
            json!("at0015")
        );
    }

    // master05 §DV_INTERVAL: boundary flags only in output when non-default.
    #[test]
    fn interval_boundary_flags_only_when_non_default() {
        let iv = json!({
            "_type": "DV_INTERVAL",
            "lower": {"_type": "DV_QUANTITY", "magnitude": 72.83, "units": "Unit"},
            "lower_included": false, "upper_unbounded": true,
            "upper_included": true, "lower_unbounded": false,
        });
        let mut out = SimNode::default();
        emit_interval(&iv, "DV_QUANTITY", &mut out);
        assert_eq!(out.attrs.get("lower_included"), Some(&json!(false)));
        assert_eq!(out.attrs.get("upper_unbounded"), Some(&json!(true)));
        // defaults are omitted
        assert!(!out.attrs.contains_key("upper_included"));
        assert!(!out.attrs.contains_key("lower_unbounded"));
    }

    // master05 §DV_MULTIMEDIA: bare = uri.value; the attribute set round-trips.
    #[test]
    fn multimedia_roundtrip() {
        let dv = json!({
            "_type": "DV_MULTIMEDIA",
            "uri": {"_type": "DV_URI", "value": "http://x/s"},
            "media_type": {"_type": "CODE_PHRASE",
                "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "IANA_media-types"},
                "code_string": "video/H261"},
            "size": 504
        });
        let mut out = SimNode::default();
        emit_leaf(&dv, "DV_MULTIMEDIA", None, &mut out);
        assert_eq!(out.bare(), Some(&json!("http://x/s")));
        assert_eq!(out.attrs.get("mediatype"), Some(&json!("video/H261")));
        let node = leaf(&[
            ("", json!("http://x/s")),
            ("mediatype", json!("video/H261")),
            ("size", json!(504)),
        ]);
        let rm = canon(&build_leaf(&node, "DV_MULTIMEDIA", None).unwrap().unwrap());
        assert_eq!(rm["uri"]["value"], json!("http://x/s"));
        assert_eq!(rm["media_type"]["code_string"], json!("video/H261"));
        assert_eq!(rm["size"], json!(504));
    }

    // master05 §DV_QUANTITY `/_normal_range` value-internal family (build side).
    #[test]
    fn quantity_normal_range_attach() {
        let mut node = leaf(&[("magnitude", json!(65.9)), ("units", json!("unit"))]);
        let nr = node.occurrence_mut("_normal_range", None);
        nr.occurrence_mut("lower", None)
            .attrs
            .insert("magnitude".into(), json!(20.5));
        nr.occurrence_mut("lower", None)
            .attrs
            .insert("units".into(), json!("unit"));
        let rm = canon(&build_leaf(&node, "DV_QUANTITY", None).unwrap().unwrap());
        assert_eq!(rm["normal_range"]["lower"]["magnitude"], json!(20.5));
        assert_eq!(rm["normal_range"]["lower"]["units"], json!("unit"));
    }
}
