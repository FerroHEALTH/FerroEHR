// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What a node of each master05 class may carry, so that nothing a document
//! gives is passed over (`simplified_formats/master05-rm_mapping.adoc`; master04
//! §Validation, "Field identifiers match WT metadata structure").
//!
//! NOTE: no openEHR spec says what becomes of a key the tables do not have: our own design refuses it by name, for dropping it loses what the sender wrote.

use crate::flat::error::FlatError;
use crate::flat::sim::SimNode;

use super::data_values::DV_ORDERED;
use super::is_known_suffix;
use super::parties::{IDENTIFIER_SEGMENT, RELATIONSHIP_TABLE_SEGMENT};

/// The class of a sub-path and whether it takes an index.
type Child<'a> = (&'a str, bool);

const ONE: bool = false;
const MANY: bool = true;

/// Refuses whatever `node`, of the class `class`, carries beside what the class
/// reads, at any depth. `limit` is the `T` of an interval or reference range.
///
/// # Errors
/// [`FlatError::UnknownSuffix`], [`FlatError::UnknownPath`], and
/// [`FlatError::InvalidValue`] for a value, an index or a `|raw` the place does
/// not take; each names the key below `path`, never a value.
pub(crate) fn refuse_unread(
    node: &SimNode,
    class: &str,
    limit: &str,
    path: &dyn Fn() -> String,
) -> Result<(), FlatError> {
    refuse_unread_suffixes(node, class, path)?;
    refuse_unread_children(node, class, limit, path)
}

/// Refuses a suffix or a bare value the class `class` does not read.
///
/// # Errors
/// As [`refuse_unread`].
pub(crate) fn refuse_unread_suffixes(
    node: &SimNode,
    class: &str,
    path: &dyn Fn() -> String,
) -> Result<(), FlatError> {
    for key in node.attrs.keys() {
        let known = if key.is_empty() {
            takes_bare(class)
        } else {
            is_known_suffix(class, key)
        };
        if known {
            continue;
        }
        if key.is_empty() {
            return Err(refusal(
                path(),
                &format!("a {class} takes its parts under their suffixes, and no value of its own"),
            ));
        }
        return Err(FlatError::UnknownSuffix {
            rm_type: class.to_owned(),
            suffix: key.to_string(),
            path: path(),
        });
    }
    let alias = match class {
        "DV_TEXT" | "DV_PARAGRAPH" | "DV_PARSABLE" => "value",
        "DV_IDENTIFIER" => "id",
        "OBJECT_REF" if node.attrs.contains_key("scheme") => "id_scheme",
        _ => return Ok(()),
    };
    let twice = class == "OBJECT_REF" || node.bare().is_some();
    if twice && node.attrs.contains_key(alias) {
        return Err(refusal(
            path() + "|" + alias,
            "is given a second time under another key: send one of them",
        ));
    }
    Ok(())
}

/// Refuses a sub-path the class `class` does not read, or an index on one that
/// occurs once.
///
/// # Errors
/// As [`refuse_unread`].
fn refuse_unread_children(
    node: &SimNode,
    class: &str,
    limit: &str,
    path: &dyn Fn() -> String,
) -> Result<(), FlatError> {
    for (seg, child) in &node.children {
        let Some((child_class, many)) = sub_path(class, limit, seg) else {
            return Err(FlatError::UnknownPath(format!("{}/{seg}", path())));
        };
        if !many {
            refuse_index(&child.occurrences, &|| format!("{}/{seg}", path()))?;
        }
        for (i, occurrence) in child.occurrences.iter().enumerate() {
            if occurrence.is_empty() {
                continue;
            }
            let at = || {
                if many {
                    format!("{}/{seg}:{i}", path())
                } else {
                    format!("{}/{seg}", path())
                }
            };
            if occurrence.raw.is_some() {
                return Err(FlatError::InvalidRaw {
                    path: at(),
                    reason: "no |raw is read at this depth: send the value it stands in as |raw"
                        .to_owned(),
                });
            }
            // An interval's `T` is its host; every other class has none of its own.
            let below = match child_class {
                "DV_INTERVAL" | "REFERENCE_RANGE" => limit_of(class, limit),
                other => other,
            };
            let coded = child_class == "DV_TEXT" && occurrence.attrs.contains_key("code");
            let child_class = if coded { "DV_CODED_TEXT" } else { child_class };
            refuse_unread(occurrence, child_class, below, &at)?;
        }
    }
    Ok(())
}

/// Refuses an occurrence past the first of a node that occurs once at `path`.
///
/// # Errors
/// [`FlatError::InvalidValue`] naming the key with its index.
pub(crate) fn refuse_index(
    occurrences: &[SimNode],
    path: &dyn Fn() -> String,
) -> Result<(), FlatError> {
    match occurrences.iter().rposition(|node| !node.is_empty()) {
        Some(at) if at > 0 => Err(refusal(
            format!("{}:{at}", path()),
            "occurs once, so it takes no index past :0",
        )),
        _ => Ok(()),
    }
}

/// The `T` of the ranges of a value of `class`.
fn limit_of<'a>(class: &'a str, limit: &'a str) -> &'a str {
    if DV_ORDERED.contains(&class) {
        class
    } else {
        limit
    }
}

fn refusal(path: String, reason: &str) -> FlatError {
    FlatError::InvalidValue {
        path,
        reason: reason.to_owned(),
    }
}

/// Whether the class has a row with no suffix in its master05 table, or the
/// builder reads a bare value for its one mandatory part.
fn takes_bare(class: &str) -> bool {
    !matches!(
        class,
        "DV_CODED_TEXT"
            | "CODE_PHRASE"
            | "DV_QUANTITY"
            | "DV_ORDINAL"
            | "DV_SCALE"
            | "DV_INTERVAL"
            | "REFERENCE_RANGE"
            | "TERM_MAPPING"
            | "PARTY_PROXY"
            | "PARTY_SELF"
            | "PARTY_IDENTIFIED"
            | "PARTY_RELATED"
            | "PARTICIPATION"
            | "OBJECT_REF"
            | "LINK"
            | "FEEDER_AUDIT"
            | "FEEDER_AUDIT_DETAILS"
            | "INSTRUCTION_DETAILS"
            | "ISM_TRANSITION"
    )
}

/// The class master05 gives the sub-path `seg` of a node of `class`.
fn sub_path<'a>(class: &str, limit: &'a str, seg: &str) -> Option<Child<'a>> {
    if DV_ORDERED.contains(&class) {
        return match seg {
            "_normal_range" => Some(("DV_INTERVAL", ONE)),
            "_other_reference_ranges" => Some(("REFERENCE_RANGE", MANY)),
            "_accuracy" if matches!(class, "DV_DATE" | "DV_DATE_TIME" | "DV_TIME") => {
                Some(("STRING", ONE))
            }
            _ => None,
        };
    }
    Some(match (class, seg) {
        ("DV_TEXT" | "DV_PARAGRAPH" | "DV_CODED_TEXT", "_language" | "_encoding")
        | ("DV_PARSABLE" | "DV_MULTIMEDIA", "_charset" | "_language")
        | ("TERM_MAPPING", "target") => ("CODE_PHRASE", ONE),
        ("DV_TEXT" | "DV_PARAGRAPH" | "DV_CODED_TEXT", "_mapping") => ("TERM_MAPPING", MANY),
        ("DV_MULTIMEDIA", "_thumbnail") | ("FEEDER_AUDIT", "original_content_multimedia") => {
            ("DV_MULTIMEDIA", ONE)
        }
        ("DV_INTERVAL" | "REFERENCE_RANGE", "lower" | "upper") => (limit, ONE),
        ("REFERENCE_RANGE", "meaning") => ("DV_TEXT", ONE),
        (
            "PARTY_PROXY" | "PARTY_IDENTIFIED" | "PARTY_RELATED" | "PARTY_SELF",
            "relationship" | RELATIONSHIP_TABLE_SEGMENT,
        )
        | ("PARTICIPATION", "relationship")
        | ("TERM_MAPPING", "purpose") => ("DV_CODED_TEXT", ONE),
        (
            "PARTY_PROXY" | "PARTY_IDENTIFIED" | "PARTY_RELATED" | "PARTY_SELF",
            IDENTIFIER_SEGMENT,
        )
        | ("FEEDER_AUDIT", "originating_system_item_id" | "feeder_system_item_id") => {
            ("DV_IDENTIFIER", MANY)
        }
        ("FEEDER_AUDIT", "originating_system_audit" | "feeder_system_audit") => {
            ("FEEDER_AUDIT_DETAILS", ONE)
        }
        ("FEEDER_AUDIT", "original_content") => ("DV_PARSABLE", ONE),
        ("FEEDER_AUDIT_DETAILS", "subject" | "provider" | "location") => ("PARTY_PROXY", ONE),
        _ => return None,
    })
}

/// The class of the `_` family `name` (without its underscore) on a value of
/// `host`, and whether it is indexed; `None` for no family of master05.
pub(super) fn family_class(name: &str) -> Option<Child<'static>> {
    Some(match name {
        "uid" | "location" | "accuracy" => ("STRING", ONE),
        "link" => ("LINK", MANY),
        "feeder_audit" => ("FEEDER_AUDIT", ONE),
        "null_flavour" => ("DV_CODED_TEXT", ONE),
        "null_reason" => ("DV_TEXT", ONE),
        "guideline_id" | "work_flow_id" => ("OBJECT_REF", ONE),
        "provider" | "health_care_facility" => ("PARTY_PROXY", ONE),
        "participation" | "other_participation" => ("PARTICIPATION", MANY),
        "instruction_details" => ("INSTRUCTION_DETAILS", ONE),
        "expiry_time" | "time_asserted" | "end_time" => ("DV_DATE_TIME", ONE),
        "wf_definition" => ("DV_PARSABLE", ONE),
        "identifier" => ("DV_IDENTIFIER", MANY),
        "reason" => ("DV_TEXT", MANY),
        "normal_range" => ("DV_INTERVAL", ONE),
        "other_reference_ranges" => ("REFERENCE_RANGE", MANY),
        "thumbnail" => ("DV_MULTIMEDIA", ONE),
        "charset" | "language" | "encoding" => ("CODE_PHRASE", ONE),
        "mapping" => ("TERM_MAPPING", MANY),
        _ => return None,
    })
}

/// Whether `suffix` is an `identifiers_<field>:<i>` of master05 §PARTICIPATION.
pub(super) fn is_inline_identifier(suffix: &str) -> bool {
    suffix
        .strip_prefix("identifiers_")
        .is_some_and(is_indexed_identifier_field)
}

/// Whether `text` is a `DV_IDENTIFIER` field with its index, `issuer:0`.
fn is_indexed_identifier_field(text: &str) -> bool {
    text.split_once(':').is_some_and(|(field, index)| {
        matches!(field, "id" | "issuer" | "assigner" | "type") && index.parse::<u32>().is_ok()
    })
}

/// Refuses what no `ctx/` key of master06 reads: a suffix or a sub-path below
/// one, an index on a key that occurs once, and a name beside
/// `ctx/composer_self`, which a `PARTY_SELF` has no place for.
///
/// # Errors
/// As [`refuse_unread`]; [`FlatError::UnknownContext`] for a key outside the
/// vocabulary is [`crate::flat::ctx::resolve`]'s.
pub(crate) fn refuse_unread_ctx(ctx: &SimNode) -> Result<(), FlatError> {
    if !ctx.attrs.is_empty() || ctx.raw.is_some() {
        return Err(refusal(
            "ctx".to_owned(),
            "takes its values under the ctx/ keys",
        ));
    }
    for (name, child) in &ctx.children {
        let many = name == "link" || name.starts_with("participation_");
        if !many {
            refuse_index(&child.occurrences, &|| format!("ctx/{name}"))?;
        }
        for (i, node) in child.occurrences.iter().enumerate() {
            let at = || {
                if many {
                    format!("ctx/{name}:{i}")
                } else {
                    format!("ctx/{name}")
                }
            };
            if let Some(seg) = node.children.keys().next() {
                return Err(FlatError::UnknownPath(format!("{}/{seg}", at())));
            }
            if node.raw.is_some() {
                return Err(FlatError::InvalidRaw {
                    path: at(),
                    reason: "a ctx/ key takes no |raw".to_owned(),
                });
            }
            if let Some(key) = node.attrs.keys().find(|key| !ctx_reads(name, key)) {
                if key.is_empty() {
                    return Err(refusal(at(), "takes its parts under their suffixes"));
                }
                return Err(FlatError::UnknownSuffix {
                    rm_type: format!("ctx/{name}"),
                    suffix: key.to_string(),
                    path: at(),
                });
            }
            if node.bare().is_some() && node.attrs.len() > 1 {
                return Err(refusal(
                    at(),
                    "is given in the compact form and by its parts: send one of them",
                ));
            }
        }
    }
    let stated = |name: &str| ctx.child(name).and_then(SimNode::bare);
    let is_self = stated("composer_self").is_some_and(|flag| flag.as_bool() == Some(true));
    if is_self && stated("composer_name").is_some() {
        return Err(refusal(
            "ctx/composer_name".to_owned(),
            "has no place beside ctx/composer_self, whose PARTY_SELF has no name",
        ));
    }
    Ok(())
}

/// Whether master06 gives `ctx/<name>` the suffix `key`, `""` being its value.
fn ctx_reads(name: &str, key: &str) -> bool {
    match name {
        "work_flow_id" => matches!(key, "id" | "type" | "id_scheme" | "namespace"),
        "health_care_facility" => matches!(key, "id" | "name"),
        "link" => matches!(key, "type" | "meaning" | "target"),
        "participation_identifiers" => key.is_empty() || is_indexed_identifier_field(key),
        _ => key.is_empty(),
    }
}
