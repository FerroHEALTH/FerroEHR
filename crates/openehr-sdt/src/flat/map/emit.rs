// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The RM → simplified-tree emitters, read from any [`Instance`]: the
//! `DATA_VALUE` leaves of the `master05-rm_mapping.adoc` DV tables (the mirror
//! of [`super::data_values`]) and the `_`-prefixed optional RM-attribute
//! families with `LINK`, `FEEDER_AUDIT`, `ISM_TRANSITION` and
//! `INSTRUCTION_DETAILS` (the mirror of [`super::structures`]).

use openehr_rm::v1_2::typing::base_name;
use serde_json::json;
use std::borrow::Cow;

use super::data_values::{DV_ORDERED, interval_limit};
use super::parties;
use crate::flat::instance::{Instance, at};
use crate::flat::sim::SimNode;

/// Insert `out.attrs[suffix]` if `v` is present and non-null. `suffix == ""` is
/// the bare datum.
pub(super) fn put<'a, I: Instance<'a>>(out: &mut SimNode, suffix: &'static str, v: Option<I>) {
    if let Some(v) = v.and_then(Instance::to_value) {
        out.attrs.insert(Cow::Borrowed(suffix), v);
    }
}

/// The `code_string` / `terminology_id.value` / `preferred_term` of a CODE_PHRASE.
fn code_phrase_parts<'a, I: Instance<'a>>(cp: I) -> (Option<I>, Option<I>, Option<I>) {
    (
        cp.attr("code_string"),
        at(cp, &["terminology_id", "value"]),
        cp.attr("preferred_term"),
    )
}

/// Emit the shared `DV_QUANTIFIED`/`DV_ORDERED` scalar extras (master05
/// §§DV_QUANTITY, DV_COUNT, DV_PROPORTION, DV_DURATION). `with_accuracy` is
/// false for the temporal family, whose accuracy is `/_accuracy`.
fn emit_quantified_extras<'a, I: Instance<'a>>(dv: I, out: &mut SimNode, with_accuracy: bool) {
    put(out, "magnitude_status", dv.attr("magnitude_status"));
    put(
        out,
        "normal_status",
        at(dv, &["normal_status", "code_string"]),
    );
    if with_accuracy {
        put(out, "accuracy", dv.attr("accuracy"));
        put(out, "accuracy_is_percent", dv.attr("accuracy_is_percent"));
    }
}

/// RM leaf value → datum attrs on `out` (the [`super`] module docs, `emit_leaf`).
#[expect(
    clippy::match_same_arms,
    reason = "the arms are kept explicit per RM type so each mapping stays readable next to its type name"
)]
pub(crate) fn emit_leaf<'a, I: Instance<'a>>(
    rm: I,
    rm_type: &str,
    list_open: Option<bool>,
    out: &mut SimNode,
) {
    let ty = rm.rm_type().unwrap_or_else(|| base_name(rm_type));
    match ty {
        // master05 §DV_TEXT; in an open DV_CODED_TEXT slot it is the `|other` branch
        // (master04 §"Open Value-Sets").
        "DV_TEXT" | "DV_PARAGRAPH" => {
            let coded_slot = base_name(rm_type) == "DV_CODED_TEXT";
            let open_slot = coded_slot && list_open != Some(false);
            let has_meta = rm.is_present("formatting") || rm.is_present("mappings");
            if open_slot {
                put(out, "other", rm.attr("value"));
            } else if has_meta {
                put(out, "value", rm.attr("value"));
            } else {
                put(out, "", rm.attr("value"));
            }
            put(out, "formatting", rm.attr("formatting"));
        }
        // master05 §DV_CODED_TEXT: `|value` (display), `|code`/`|terminology`
        // (defining_code), `|preferred_term`, `|formatting`.
        "DV_CODED_TEXT" => {
            put(out, "value", rm.attr("value"));
            if let Some(dc) = rm.attr("defining_code") {
                let (code, term, pref) = code_phrase_parts(dc);
                put(out, "code", code);
                put(out, "terminology", term);
                put(out, "preferred_term", pref);
            }
            put(out, "formatting", rm.attr("formatting"));
        }
        // master05 has no §DV_STATE table, so the value goes out whole as
        // master04 §Raw canonical JSON (`|raw`), the one specified carrier.
        "DV_STATE" => out.raw = rm.to_raw(),
        // master05 §CODE_PHRASE.
        "CODE_PHRASE" => {
            let (code, term, pref) = code_phrase_parts(rm);
            put(out, "code", code);
            put(out, "terminology", term);
            put(out, "preferred_term", pref);
        }
        // master05 §DV_QUANTITY (RM `units` field → the `|units` suffix).
        "DV_QUANTITY" => {
            put(out, "magnitude", rm.attr("magnitude"));
            put(out, "units", rm.attr("units"));
            put(out, "units_system", rm.attr("units_system"));
            put(out, "units_display_name", rm.attr("units_display_name"));
            put(out, "precision", rm.attr("precision"));
            emit_quantified_extras(rm, out, true);
        }
        // master05 §DV_COUNT: the bare value is `magnitude`.
        "DV_COUNT" => {
            put(out, "", rm.attr("magnitude"));
            emit_quantified_extras(rm, out, true);
        }
        // master05 §DV_PROPORTION: numerator/denominator/type/precision, plus the
        // bare magnitude "calculated on output".
        "DV_PROPORTION" => {
            put(out, "numerator", rm.attr("numerator"));
            put(out, "denominator", rm.attr("denominator"));
            put(out, "type", rm.attr("type"));
            put(out, "precision", rm.attr("precision"));
            if let (Some(n), Some(d)) = (
                rm.attr("numerator").and_then(Instance::as_f64),
                rm.attr("denominator").and_then(Instance::as_f64),
            ) && d != 0.0
            {
                out.attrs.insert(Cow::Borrowed(""), json!(n / d));
            }
            emit_quantified_extras(rm, out, true);
        }
        // master05 §DV_ORDINAL: `|value`/`|code` (the symbol), `|ordinal` (value).
        "DV_ORDINAL" => {
            put(out, "value", at(rm, &["symbol", "value"]));
            emit_symbol_code(rm, out);
            put(out, "ordinal", rm.attr("value"));
        }
        // DV_SCALE mirrors DV_ORDINAL with a Real `|scale` in place of `|ordinal`.
        "DV_SCALE" => {
            put(out, "value", at(rm, &["symbol", "value"]));
            emit_symbol_code(rm, out);
            put(out, "scale", rm.attr("value"));
        }
        // master05 §DV_BOOLEAN: bare boolean.
        "DV_BOOLEAN" => put(out, "", rm.attr("value")),
        // master05 §DV_DURATION: bare ISO-8601 duration + the amount extras.
        "DV_DURATION" => {
            put(out, "", rm.attr("value"));
            emit_quantified_extras(rm, out, true);
        }
        // master05 §§DV_DATE, DV_DATE_TIME, DV_TIME: bare ISO-8601 value; the
        // `accuracy` (a DV_DURATION) is the `/_accuracy` sub-path, emitted by
        // the `_`-attribute layer.
        "DV_DATE_TIME" | "DV_DATE" | "DV_TIME" => {
            put(out, "", rm.attr("value"));
            emit_quantified_extras(rm, out, false);
        }
        // master05 §§DV_URI, DV_EHR_URI: bare string.
        "DV_URI" | "DV_EHR_URI" => put(out, "", rm.attr("value")),
        // master05 §DV_PARSABLE: bare value + `|formalism`.
        "DV_PARSABLE" => {
            put(out, "", rm.attr("value"));
            put(out, "formalism", rm.attr("formalism"));
        }
        // master05 §DV_IDENTIFIER — delegated to the party/identifier module.
        "DV_IDENTIFIER" => parties::emit_identifier(rm, out),
        // master05 §§PARTY_SELF, PARTY_IDENTIFIED, PARTY_RELATED.
        "PARTY_PROXY" | "PARTY_SELF" | "PARTY_IDENTIFIED" | "PARTY_RELATED" => {
            parties::emit_party_as(rm, "PERSON", out);
        }
        // master05 §DV_MULTIMEDIA: bare = `uri.value`, plus the attribute set;
        // `/_thumbnail`, `/_charset`, `/_language` are `_`-attribute sub-paths.
        "DV_MULTIMEDIA" => emit_multimedia(rm, out),
        // master05 §DV_INTERVAL: the one leaf whose endpoints are sub-paths.
        "DV_INTERVAL" => {
            emit_interval(rm, &interval_limit(rm_type), out);
        }
        // Any remaining `DV_*` leaf falls back to its scalar `value`.
        _ => put(out, "", rm.attr("value")),
    }
}

fn emit_symbol_code<'a, I: Instance<'a>>(rm: I, out: &mut SimNode) {
    if let Some(dc) = at(rm, &["symbol", "defining_code"]) {
        let (code, term, _) = code_phrase_parts(dc);
        put(out, "code", code);
        put(out, "terminology", term);
    }
}

/// Whether `text` is a `DV_TEXT` of a value alone, all a String suffix of
/// master05 carries.
pub(super) fn is_plain_text<'a, I: Instance<'a>>(text: I) -> bool {
    text.rm_type().is_none_or(|class| class == "DV_TEXT")
        && ![
            "hyperlink",
            "formatting",
            "mappings",
            "language",
            "encoding",
        ]
        .iter()
        .any(|part| text.is_present(part))
}

/// Whether the master05 keys carry the leaf `value` whole. One with an attribute
/// no table has a row for goes out as `|raw` (master04 §Raw canonical JSON).
pub(crate) fn leaf_survives<'a, I: Instance<'a>>(value: I) -> bool {
    match value.rm_type() {
        Some("DV_TEXT" | "DV_PARAGRAPH" | "DV_CODED_TEXT") => !value.is_present("hyperlink"),
        Some("DV_ORDINAL" | "DV_SCALE") => value.attr("symbol").is_none_or(|symbol| {
            ![
                "hyperlink",
                "formatting",
                "mappings",
                "language",
                "encoding",
            ]
            .iter()
            .any(|part| symbol.is_present(part))
                && at(symbol, &["defining_code", "preferred_term"]).is_none()
        }),
        _ => true,
    }
}

fn emit_multimedia<'a, I: Instance<'a>>(rm: I, out: &mut SimNode) {
    if let Some(uri) = rm.attr("uri") {
        put(out, "", uri.attr("value"));
    }
    if let Some(mt) = rm.attr("media_type") {
        put(out, "mediatype", mt.attr("code_string"));
    }
    put(out, "alternatetext", rm.attr("alternate_text"));
    put(out, "size", rm.attr("size"));
    if let Some(ca) = rm.attr("compression_algorithm") {
        put(out, "compression_algorithm", ca.attr("code_string"));
    }
    put(out, "integrity_check", rm.attr("integrity_check"));
    if let Some(ica) = rm.attr("integrity_check_algorithm") {
        put(out, "integrity_check_algorithm", ica.attr("code_string"));
    }
    put(out, "data", rm.attr("data"));
}

/// Emit the value-internal `_`-families of a leaf value (master05 per-type
/// tables).
pub(super) fn emit_value_internal<'a, I: Instance<'a>>(rm: I, ty: &str, out: &mut SimNode) {
    match ty {
        "DV_TEXT" | "DV_PARAGRAPH" | "DV_CODED_TEXT" => emit_text_meta(rm, out),
        "DV_PARSABLE" => {
            emit_code_phrase_sub(rm.attr("charset"), "_charset", out);
            emit_code_phrase_sub(rm.attr("language"), "_language", out);
        }
        "DV_MULTIMEDIA" => {
            if let Some(t) = rm.attr("thumbnail") {
                emit_leaf(
                    t,
                    "DV_MULTIMEDIA",
                    None,
                    out.occurrence_mut("_thumbnail", None),
                );
            }
            emit_code_phrase_sub(rm.attr("charset"), "_charset", out);
            emit_code_phrase_sub(rm.attr("language"), "_language", out);
        }
        _ => {}
    }
    if DV_ORDERED.contains(&ty) {
        emit_reference_ranges(rm, ty, out);
        if matches!(ty, "DV_DATE" | "DV_DATE_TIME" | "DV_TIME")
            && let Some(acc) = at(rm, &["accuracy", "value"]).and_then(Instance::to_value)
        {
            out.occurrence_mut("_accuracy", None)
                .attrs
                .insert(Cow::Borrowed(""), acc);
        }
    }
}

/// `_language`/`_encoding` (CODE_PHRASE) + `_mapping:i` (TERM_MAPPING) on a
/// DV_TEXT-family value (master05 §§DV_TEXT, DV_CODED_TEXT, TERM_MAPPING).
fn emit_text_meta<'a, I: Instance<'a>>(rm: I, out: &mut SimNode) {
    emit_code_phrase_sub(rm.attr("language"), "_language", out);
    emit_code_phrase_sub(rm.attr("encoding"), "_encoding", out);
    if let Some(maps) = rm.members("mappings") {
        for (i, m) in maps.into_iter().enumerate() {
            let child = out.occurrence_mut("_mapping", Some(u32::try_from(i).unwrap_or(u32::MAX)));
            put(child, "match", m.attr("match"));
            emit_code_phrase_sub(m.attr("target"), "target", child);
            if let Some(purpose) = m.attr("purpose") {
                emit_leaf(
                    purpose,
                    "DV_CODED_TEXT",
                    None,
                    child.occurrence_mut("purpose", None),
                );
            }
        }
    }
}

fn emit_code_phrase_sub<'a, I: Instance<'a>>(cp: Option<I>, name: &str, out: &mut SimNode) {
    let Some(cp) = cp else {
        return;
    };
    emit_leaf(cp, "CODE_PHRASE", None, out.occurrence_mut(name, None));
}

/// `_normal_range` (DV_INTERVAL`<T>`) + `_other_reference_ranges:i`
/// (REFERENCE_RANGE`<T>`), endpoints emitted via [`emit_leaf`] for `T`
/// (master05 §§DV_INTERVAL, REFERENCE_RANGE).
fn emit_reference_ranges<'a, I: Instance<'a>>(rm: I, t: &str, out: &mut SimNode) {
    if let Some(nr) = rm.attr("normal_range") {
        emit_interval(nr, t, out.occurrence_mut("_normal_range", None));
    }
    if let Some(ranges) = rm.members("other_reference_ranges") {
        for (i, r) in ranges.into_iter().enumerate() {
            let child = out.occurrence_mut(
                "_other_reference_ranges",
                Some(u32::try_from(i).unwrap_or(u32::MAX)),
            );
            if let Some(range) = r.attr("range") {
                emit_interval(range, t, child);
            }
            if let Some(meaning) = r.attr("meaning") {
                let mty = meaning.rm_type().unwrap_or("DV_TEXT");
                emit_leaf(meaning, mty, None, child.occurrence_mut("meaning", None));
            }
        }
    }
}

/// A DV_INTERVAL: `/lower`, `/upper` and each flag that differs from its
/// default (master05 §DV_INTERVAL).
pub(super) fn emit_interval<'a, I: Instance<'a>>(iv: I, t: &str, out: &mut SimNode) {
    if let Some(lower) = iv.attr("lower") {
        emit_leaf(lower, t, None, out.occurrence_mut("lower", None));
    }
    if let Some(upper) = iv.attr("upper") {
        emit_leaf(upper, t, None, out.occurrence_mut("upper", None));
    }
    for (field, limit, default) in [
        ("lower_unbounded", "lower", false),
        ("upper_unbounded", "upper", false),
        ("lower_included", "lower", true),
        ("upper_included", "upper", true),
    ] {
        if let Some(b) = iv.attr(field).and_then(Instance::as_bool)
            // A side with neither a limit nor the flag reads as unbounded, so a stored
            // `false` there is written out.
            && (b != default || (field.ends_with("unbounded") && iv.attr(limit).is_none()))
        {
            out.attrs.insert(Cow::Borrowed(field), json!(b));
        }
    }
}

// ── the `_`-prefixed RM-attribute families ─────────────────────────────────────

/// The `_`-prefixed families present on `rm` (the [`super`] module docs, `emit_rm_attrs`).
pub(crate) fn emit_rm_attrs<'a, I: Instance<'a>>(rm: I, rm_type: &str, out: &mut SimNode) {
    let ty = rm.rm_type().unwrap_or_else(|| base_name(rm_type));

    if is_locatable(ty) {
        emit_locatable_attrs(rm, out);
    }
    match ty {
        "ELEMENT" => emit_element_attrs(rm, out),
        "OBSERVATION" | "EVALUATION" | "INSTRUCTION" | "ACTION" | "ADMIN_ENTRY" => {
            emit_entry_attrs(rm, ty, out);
        }
        // NOTE: master05 §§PARTY_IDENTIFIED, PARTY_RELATED: the party `_identifier:i`
        // family is emitted only by [`parties::emit_party`].
        "ISM_TRANSITION" => emit_ism_transition_attrs(rm, out),
        "EVENT_CONTEXT" => emit_event_context_attrs(rm, out),
        _ => {}
    }

    // The value-internal families of a `DV_*` leaf (ranges / accuracy / text
    // meta / multimedia thumbnail+charset+language).
    emit_value_internal(rm, ty, out);
}

/// The LOCATABLE families: `_uid`, the `_link:i` list and `_feeder_audit`
/// (master05 §LOCATABLE).
fn emit_locatable_attrs<'a, I: Instance<'a>>(rm: I, out: &mut SimNode) {
    if let Some(uid) = at(rm, &["uid", "value"]).and_then(Instance::to_value) {
        out.occurrence_mut("_uid", None)
            .attrs
            .insert(Cow::Borrowed(""), uid);
    }
    if let Some(links) = rm.members("links") {
        for (i, link) in links.into_iter().enumerate() {
            emit_link(
                link,
                out.occurrence_mut("_link", Some(u32::try_from(i).unwrap_or(u32::MAX))),
            );
        }
    }
    if let Some(fa) = rm.attr("feeder_audit") {
        let target = out.occurrence_mut("_feeder_audit", None);
        if audit_parties_survive(fa) {
            emit_feeder_audit(fa, target);
        } else if let Some(raw) = fa.to_raw() {
            target.raw = Some(raw);
        }
    }
}

/// Whether both FEEDER_AUDIT_DETAILS survive the master05 suffixes: no
/// `other_details`, which has no row, and each party
/// ([`parties::ref_type_survives`]); otherwise the audit is `|raw`.
fn audit_parties_survive<'a, I: Instance<'a>>(fa: I) -> bool {
    ["originating_system_audit", "feeder_system_audit"]
        .iter()
        .filter_map(|details| fa.attr(details))
        .all(|details| !details.is_present("other_details"))
        && ["originating_system_audit", "feeder_system_audit"]
            .iter()
            .filter_map(|details| fa.attr(details))
            .flat_map(|details| {
                ["location", "subject", "provider"]
                    .iter()
                    .filter_map(move |party| details.attr(party))
            })
            .all(|party| parties::ref_type_survives(party, "PERSON"))
}

/// The ELEMENT families: `_null_flavour` and `_null_reason` (master05
/// §ELEMENT).
fn emit_element_attrs<'a, I: Instance<'a>>(rm: I, out: &mut SimNode) {
    if let Some(nf) = rm.attr("null_flavour") {
        emit_leaf(
            nf,
            "DV_CODED_TEXT",
            None,
            out.occurrence_mut("_null_flavour", None),
        );
    }
    if let Some(nr) = rm.attr("null_reason") {
        emit_leaf(
            nr,
            "DV_TEXT",
            None,
            out.occurrence_mut("_null_reason", None),
        );
    }
}

/// The ENTRY families, plus the INSTRUCTION and ACTION additions (master05
/// §§ENTRY, INSTRUCTION, ACTION).
fn emit_entry_attrs<'a, I: Instance<'a>>(rm: I, ty: &str, out: &mut SimNode) {
    if let Some(o) = rm.attr("guideline_id") {
        parties::emit_object_ref(o, out.occurrence_mut("_guideline_id", None));
    }
    if let Some(o) = rm.attr("workflow_id") {
        parties::emit_object_ref(o, out.occurrence_mut("_work_flow_id", None));
    }
    if let Some(p) = rm.attr("provider") {
        parties::emit_party_as(p, "PERSON", out.occurrence_mut("_provider", None));
    }
    if let Some(parts) = rm.members("other_participations") {
        for (i, p) in parts.into_iter().enumerate() {
            parties::emit_participation(
                p,
                out.occurrence_mut(
                    "_other_participation",
                    Some(u32::try_from(i).unwrap_or(u32::MAX)),
                ),
            );
        }
    }
    if ty == "EVALUATION"
        && let Some(ta) = rm.attr("time_asserted")
    {
        emit_leaf(
            ta,
            "DV_DATE_TIME",
            None,
            out.occurrence_mut("_time_asserted", None),
        );
    }
    if ty == "INSTRUCTION" {
        if let Some(et) = rm.attr("expiry_time") {
            emit_leaf(
                et,
                "DV_DATE_TIME",
                None,
                out.occurrence_mut("_expiry_time", None),
            );
        }
        if let Some(wf) = rm.attr("wf_definition") {
            emit_leaf(
                wf,
                "DV_PARSABLE",
                None,
                out.occurrence_mut("_wf_definition", None),
            );
        }
    }
    if ty == "ACTION"
        && let Some(det) = rm.attr("instruction_details")
    {
        emit_instruction_details(det, out.occurrence_mut("_instruction_details", None));
    }
}

/// The ISM_TRANSITION family: the `_reason:i` DV_TEXT list (master05
/// §ISM_TRANSITION).
fn emit_ism_transition_attrs<'a, I: Instance<'a>>(rm: I, out: &mut SimNode) {
    let Some(reasons) = rm.members("reason") else {
        return;
    };
    for (i, r) in reasons.into_iter().enumerate() {
        emit_leaf(
            r,
            "DV_TEXT",
            None,
            out.occurrence_mut("_reason", Some(u32::try_from(i).unwrap_or(u32::MAX))),
        );
    }
}

/// The EVENT_CONTEXT families (master05 §EVENT_CONTEXT), for a walker rendering
/// EVENT_CONTEXT through the tree; `end_time` and `location` surface as `ctx/`
/// scalars (master06).
fn emit_event_context_attrs<'a, I: Instance<'a>>(rm: I, out: &mut SimNode) {
    if let Some(hcf) = rm.attr("health_care_facility") {
        parties::emit_party_as(
            hcf,
            "ORGANISATION",
            out.occurrence_mut("_health_care_facility", None),
        );
    }
    if let Some(parts) = rm.members("participations") {
        for (i, p) in parts.into_iter().enumerate() {
            parties::emit_participation(
                p,
                out.occurrence_mut("_participation", Some(u32::try_from(i).unwrap_or(u32::MAX))),
            );
        }
    }
}

fn is_locatable(ty: &str) -> bool {
    matches!(
        ty,
        "COMPOSITION"
            | "SECTION"
            | "OBSERVATION"
            | "EVALUATION"
            | "INSTRUCTION"
            | "ACTION"
            | "ADMIN_ENTRY"
            | "GENERIC_ENTRY"
            | "CLUSTER"
            | "ELEMENT"
    )
}

/// LINK → `|type`/`|meaning`/`|target` (master05 §LINK).
fn emit_link<'a, I: Instance<'a>>(link: I, out: &mut SimNode) {
    if !["type", "meaning"]
        .iter()
        .all(|part| link.attr(part).is_none_or(is_plain_text))
        && let Some(raw) = link.to_raw()
    {
        out.raw = Some(raw);
        return;
    }
    for (attr, suffix) in [
        ("type", "type"),
        ("meaning", "meaning"),
        ("target", "target"),
    ] {
        if let Some(v) = at(link, &[attr, "value"]).and_then(Instance::to_value) {
            out.attrs.insert(Cow::Borrowed(suffix), v);
        }
    }
}

/// FEEDER_AUDIT (master05 §FEEDER_AUDIT): the two `*_system_audit`
/// FEEDER_AUDIT_DETAILS, `original_content`(`_multimedia`), and the
/// `*_system_item_id:i` DV_IDENTIFIER lists.
fn emit_feeder_audit<'a, I: Instance<'a>>(fa: I, out: &mut SimNode) {
    if let Some(d) = fa.attr("originating_system_audit") {
        emit_audit_details(d, out.occurrence_mut("originating_system_audit", None));
    }
    if let Some(d) = fa.attr("feeder_system_audit") {
        emit_audit_details(d, out.occurrence_mut("feeder_system_audit", None));
    }
    if let Some(oc) = fa.attr("original_content") {
        let ty = oc.rm_type().unwrap_or("DV_PARSABLE");
        let name = if ty == "DV_MULTIMEDIA" {
            "original_content_multimedia"
        } else {
            "original_content"
        };
        emit_leaf(oc, ty, None, out.occurrence_mut(name, None));
    }
    for (arr_key, seg) in [
        ("originating_system_item_ids", "originating_system_item_id"),
        ("feeder_system_item_ids", "feeder_system_item_id"),
    ] {
        if let Some(ids) = fa.members(arr_key) {
            for (i, id) in ids.into_iter().enumerate() {
                parties::emit_identifier(
                    id,
                    out.occurrence_mut(seg, Some(u32::try_from(i).unwrap_or(u32::MAX))),
                );
            }
        }
    }
}

/// FEEDER_AUDIT_DETAILS (master05 §FEEDER_AUDIT_DETAILS): `|system_id`,
/// `|version_id`, `|time`, and the `location`/`subject`/`provider` parties.
fn emit_audit_details<'a, I: Instance<'a>>(d: I, out: &mut SimNode) {
    if let Some(v) = d.attr("system_id").and_then(Instance::to_value) {
        out.attrs.insert(Cow::Borrowed("system_id"), v);
    }
    if let Some(v) = d.attr("version_id").and_then(Instance::to_value) {
        out.attrs.insert(Cow::Borrowed("version_id"), v);
    }
    if let Some(v) = at(d, &["time", "value"]).and_then(Instance::to_value) {
        out.attrs.insert(Cow::Borrowed("time"), v);
    }
    for party in ["location", "subject", "provider"] {
        if let Some(p) = d.attr(party) {
            parties::emit_party(p, out.occurrence_mut(party, None));
        }
    }
}

/// Whether the three master05 suffixes carry `det` whole: no `wf_details`, and a
/// reference of the namespace and type the builder writes, which have no row.
fn instruction_details_survive<'a, I: Instance<'a>>(det: I) -> bool {
    let of = |steps: &[&str]| at(det, steps).and_then(Instance::as_str);
    let versioned = of(&["instruction_id", "id", "value"]).is_some_and(|id| id.contains("::"));
    let class = if versioned {
        "COMPOSITION"
    } else {
        "VERSIONED_COMPOSITION"
    };
    !det.is_present("wf_details")
        && of(&["instruction_id", "namespace"]).is_none_or(|name| name == "EHR")
        && of(&["instruction_id", "type"]).is_none_or(|name| name == class)
}

/// INSTRUCTION_DETAILS (master05 §INSTRUCTION_DETAILS): `|path`,
/// `|composition_uid` and `|activity_id` on the `_instruction_details` node.
fn emit_instruction_details<'a, I: Instance<'a>>(det: I, out: &mut SimNode) {
    if !instruction_details_survive(det)
        && let Some(raw) = det.to_raw()
    {
        out.raw = Some(raw);
        return;
    }
    if let Some(iid) = det.attr("instruction_id") {
        if let Some(v) = iid.attr("path").and_then(Instance::to_value) {
            out.attrs.insert(Cow::Borrowed("path"), v);
        }
        if let Some(v) = at(iid, &["id", "value"]).and_then(Instance::to_value) {
            out.attrs.insert(Cow::Borrowed("composition_uid"), v);
        }
    }
    if let Some(aid) = det.attr("activity_id").and_then(Instance::to_value) {
        out.attrs.insert(Cow::Borrowed("activity_id"), aid);
    }
}
