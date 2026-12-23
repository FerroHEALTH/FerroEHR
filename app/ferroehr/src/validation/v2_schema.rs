// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the v2 AM 1.4 schema refuses and the v1 one allows, checked on the
//! upload of a v2-namespace OPT.
//!
//! A document is valid by the schema of its own namespace, and the
//! `openehr_its::opt14` reader takes what either schema allows. So a v1 OPT
//! is untouched here, and a stored template is read back without this check.
//!
//! - The Release-1.0.2 ordinal shape (SPECPR-492,
//!   `components/AM/Release-1.4/OpenehrProfile.xsd` on ITS-XML `master`).
//!   `components/AM/Release-1.4/README.adoc` §Ordinal and scale constraints:
//!   "`xsi:type="DV_ORDINAL"` or `xsi:type="DV_SCALE"` on a `list` or
//!   `assumed_value` element, and `xsi:type="DV_CODED_TEXT"` on a `symbol`,
//!   are no longer accepted".
//! - A `C_PRIMITIVE_OBJECT` without its `item` (SPECPR-432,
//!   `components/AM/Release-1.4/Archetype.xsd` on ITS-XML `master`).
//! - An empty `formatting` of an ordinal or scale symbol: a `NonEmptyString`
//!   in every v2 schema (`components/RM/Release-1.0.2/DataTypes.xsd`).
//!
//! FerroEHR pins ITS-XML at its `master`, so the ordinal rule holds under every
//! profile (#5258). No ITS-XML release carries SPECPR-432, and only the
//! `development` profile refuses a missing `item`.

use quick_xml::NsReader;
use quick_xml::events::{BytesStart, Event};
use quick_xml::name::ResolveResult;

use crate::config::profile::SpecProfile;
use crate::error::{ServiceError, Violation};

/// The namespace of the v2 schemas.
const V2_NAMESPACE: &str = "http://schemas.openehr.org/v2";
/// The XML Schema instance namespace `xsi:type` lives in.
const XSI_NAMESPACE: &str = "http://www.w3.org/2001/XMLSchema-instance";
/// The constraint classes whose `list` and `assumed_value` SPECPR-492 retyped.
const ORDINAL_CONSTRAINTS: [&str; 2] = ["C_DV_ORDINAL", "C_DV_SCALE"];
/// The value elements of those constraints.
const VALUE_ELEMENTS: [&str; 2] = ["list", "assumed_value"];
/// The RM types a value element may no longer name.
const OLD_VALUE_TYPES: [&str; 2] = ["DV_ORDINAL", "DV_SCALE"];
/// The RM type a value element's `symbol` may no longer name.
const OLD_SYMBOL_TYPE: &str = "DV_CODED_TEXT";

/// The constraint class whose `item` SPECPR-432 made mandatory.
const PRIMITIVE_CONSTRAINT: &str = "C_PRIMITIVE_OBJECT";

/// One open element: its local name, its `xsi:type` with the prefix dropped,
/// and what it holds so far.
struct Frame {
    name: String,
    xsi_type: Option<String>,
    has_text: bool,
    has_item: bool,
}

/// Refuses a v2-namespace OPT the v2 schema of `profile` does not allow.
///
/// # Errors
///
/// [`ServiceError::Unprocessable`] naming the first element the schema
/// refuses, or describing the XML parse failure.
pub(crate) fn validate_opt_v2_schema(xml: &str, profile: SpecProfile) -> Result<(), ServiceError> {
    let development = profile == SpecProfile::Development;
    let mut reader = NsReader::from_str(xml);
    let mut stack: Vec<Frame> = Vec::new();
    loop {
        let (namespace, event) = reader.read_resolved_event().map_err(malformed)?;
        let in_v2 = matches!(namespace, ResolveResult::Bound(ns) if ns.as_ref() == V2_NAMESPACE);
        let (start, open) = match event {
            Event::Start(start) => (start, true),
            Event::Empty(start) => (start, false),
            Event::End(_) => {
                if let Some(frame) = stack.pop() {
                    closed(&stack, &frame, development)?;
                }
                continue;
            }
            Event::Text(_) | Event::CData(_) | Event::GeneralRef(_) => {
                if let Some(frame) = stack.last_mut() {
                    frame.has_text = true;
                }
                continue;
            }
            Event::Eof => return Ok(()),
            _ => continue,
        };
        if stack.is_empty() && !in_v2 {
            return Ok(());
        }
        let frame = Frame {
            name: start.local_name().as_ref().to_owned(),
            xsi_type: xsi_type(&reader, &start)?,
            has_text: false,
            has_item: false,
        };
        if let Some(old) = old_shape(&stack, &frame) {
            return Err(refusal(
                &stack,
                &frame.name,
                format!(
                    "carries xsi:type=\"{old}\", which the AM 1.4 schema no longer \
                     accepts here (ITS-XML SPECPR-492: write the entry as an ORDINAL or SCALE \
                     with no xsi:type)"
                ),
            ));
        }
        if frame.name == "item"
            && let Some(parent) = stack.last_mut()
        {
            parent.has_item = true;
        }
        if open {
            stack.push(frame);
        } else {
            closed(&stack, &frame, development)?;
        }
    }
}

/// Checks what only the whole of `frame`, a child of the last of `stack`, shows.
fn closed(stack: &[Frame], frame: &Frame, development: bool) -> Result<(), ServiceError> {
    if development && frame.xsi_type.as_deref() == Some(PRIMITIVE_CONSTRAINT) && !frame.has_item {
        return Err(refusal(
            stack,
            &frame.name,
            "is a C_PRIMITIVE_OBJECT without its item, which the development AM 1.4 schema \
             requires (ITS-XML SPECPR-432)"
                .to_owned(),
        ));
    }
    if frame.name == "formatting" && !frame.has_text && in_ordinal_symbol(stack) {
        return Err(refusal(
            stack,
            &frame.name,
            "is empty, and the v2 schema requires at least one character: leave it out".to_owned(),
        ));
    }
    Ok(())
}

/// Whether the last of `stack` is the symbol of an ordinal or scale constraint.
fn in_ordinal_symbol(stack: &[Frame]) -> bool {
    let [.., constraint, value, symbol] = stack else {
        return false;
    };
    symbol.name == "symbol"
        && VALUE_ELEMENTS.contains(&value.name.as_str())
        && constraint
            .xsi_type
            .as_deref()
            .is_some_and(|t| ORDINAL_CONSTRAINTS.contains(&t))
}

/// The old `xsi:type` `frame` carries in the place SPECPR-492 retyped, if any.
fn old_shape<'a>(stack: &[Frame], frame: &'a Frame) -> Option<&'a str> {
    let xsi_type = frame.xsi_type.as_deref()?;
    let is_constraint = |f: Option<&Frame>| {
        f.and_then(|f| f.xsi_type.as_deref())
            .is_some_and(|t| ORDINAL_CONSTRAINTS.contains(&t))
    };
    let parent = stack.last();
    if VALUE_ELEMENTS.contains(&frame.name.as_str())
        && OLD_VALUE_TYPES.contains(&xsi_type)
        && is_constraint(parent)
    {
        return Some(xsi_type);
    }
    let grandparent = stack.len().checked_sub(2).and_then(|i| stack.get(i));
    let under_value = parent.is_some_and(|p| VALUE_ELEMENTS.contains(&p.name.as_str()))
        && is_constraint(grandparent);
    (frame.name == "symbol" && xsi_type == OLD_SYMBOL_TYPE && under_value).then_some(xsi_type)
}

/// The element's `xsi:type`, its prefix dropped.
fn xsi_type(
    reader: &NsReader<&[u8]>,
    start: &BytesStart<'_>,
) -> Result<Option<String>, ServiceError> {
    for attribute in start.attributes() {
        let attribute = attribute.map_err(malformed)?;
        let (namespace, local) = reader.resolver().resolve_attribute(attribute.key);
        let is_xsi = matches!(namespace, ResolveResult::Bound(ns) if ns.as_ref() == XSI_NAMESPACE);
        if is_xsi && local.as_ref() == "type" {
            let value: &str = &attribute.value;
            let name = value.rsplit_once(':').map_or(value, |(_, name)| name);
            return Ok(Some(name.trim().to_owned()));
        }
    }
    Ok(None)
}

fn refusal(stack: &[Frame], name: &str, detail: String) -> ServiceError {
    let path = stack
        .iter()
        .map(|frame| frame.name.as_str())
        .chain(std::iter::once(name))
        .fold(String::new(), |path, step| format!("{path}/{step}"));
    ServiceError::content_invalid(Violation::new(detail).with_path(path))
}

fn malformed(e: impl std::fmt::Display) -> ServiceError {
    ServiceError::content_invalid(Violation::new(format!(
        "operational template XML is malformed: {e}"
    )))
}

#[cfg(test)]
mod tests {
    use super::validate_opt_v2_schema;
    use crate::config::profile::SpecProfile;
    use crate::error::ServiceError;

    const SYMBOL: &str = "<defining_code><terminology_id><value>local</value></terminology_id>\
                          <code_string>at0014</code_string></defining_code>";

    /// An OPT in `namespace` with one ordinal constraint of class `class`,
    /// whose value element `element` carries `xsi_type` and whose symbol
    /// carries `symbol_type`.
    fn opt(
        namespace: &str,
        class: &str,
        element: &str,
        xsi_type: Option<&str>,
        symbol_type: Option<&str>,
    ) -> String {
        let typed = |t: Option<&str>| t.map_or_default(|t| format!(" xsi:type=\"{t}\""));
        format!(
            "<?xml version=\"1.0\"?>\
             <template xmlns=\"{namespace}\" \
             xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">\
             <definition><attributes><children xsi:type=\"{class}\">\
             <rm_type_name>{rm}</rm_type_name><node_id/>\
             <{element}{value_type}><value>1</value><symbol{symbol_attr}>{SYMBOL}</symbol></{element}>\
             </children></attributes></definition></template>",
            rm = class.trim_start_matches("C_"),
            value_type = typed(xsi_type),
            symbol_attr = typed(symbol_type),
        )
    }

    const V1: &str = "http://schemas.openehr.org/v1";
    const V2: &str = "http://schemas.openehr.org/v2";

    fn refused_path(xml: &str) -> String {
        match validate_opt_v2_schema(xml, SpecProfile::Development) {
            Err(ServiceError::Unprocessable { violation, .. }) => {
                violation.path().unwrap_or_default().to_owned()
            }
            other => panic!("expected the old ordinal shape to be refused, got {other:?}"),
        }
    }

    #[test]
    fn the_v2_namespace_refuses_an_old_value_type_on_list_and_assumed_value() {
        for (class, old) in [("C_DV_ORDINAL", "DV_ORDINAL"), ("C_DV_SCALE", "DV_SCALE")] {
            for element in ["list", "assumed_value"] {
                let path = refused_path(&opt(V2, class, element, Some(old), None));
                assert!(
                    path.ends_with(&format!("/children/{element}")),
                    "{class} {element}: {path}"
                );
            }
        }
    }

    #[test]
    fn the_v2_namespace_refuses_a_coded_text_symbol() {
        let path = refused_path(&opt(
            V2,
            "C_DV_ORDINAL",
            "list",
            None,
            Some("DV_CODED_TEXT"),
        ));
        assert!(path.ends_with("/list/symbol"), "{path}");
    }

    #[test]
    fn a_prefixed_xsi_type_is_read_by_its_local_name() {
        let xml = opt(V2, "C_DV_ORDINAL", "list", Some("v2:DV_ORDINAL"), None).replace(
            "<template xmlns=",
            "<template xmlns:v2=\"http://schemas.openehr.org/v2\" xmlns=",
        );
        refused_path(&xml);
    }

    #[test]
    fn the_v2_namespace_accepts_the_new_shape() {
        for class in ["C_DV_ORDINAL", "C_DV_SCALE"] {
            let xml = opt(V2, class, "list", None, None);
            for profile in [SpecProfile::Development, SpecProfile::Stable] {
                assert!(validate_opt_v2_schema(&xml, profile).is_ok(), "{profile}");
            }
        }
    }

    // NOTE: ITS-XML SPECPR-492 on the pinned master (#5258); the owner dropped the
    // profile split of #6930, so the whole old shape is refused under every profile.
    #[test]
    fn the_old_value_type_and_symbol_together_are_refused_under_both_profiles() {
        let xml = opt(
            V2,
            "C_DV_ORDINAL",
            "list",
            Some("DV_ORDINAL"),
            Some("DV_CODED_TEXT"),
        );
        for profile in [SpecProfile::Development, SpecProfile::Stable] {
            let Err(ServiceError::Unprocessable { violation, .. }) =
                validate_opt_v2_schema(&xml, profile)
            else {
                panic!("{profile}: the old ordinal shape must be refused");
            };
            let path = violation.path().unwrap_or_default();
            assert!(path.ends_with("/children/list"), "{profile}: {path}");
        }
    }

    #[test]
    fn the_v1_namespace_keeps_the_old_shape_under_both_profiles() {
        let xml = opt(
            V1,
            "C_DV_ORDINAL",
            "list",
            Some("DV_ORDINAL"),
            Some("DV_CODED_TEXT"),
        );
        for profile in [SpecProfile::Development, SpecProfile::Stable] {
            assert!(validate_opt_v2_schema(&xml, profile).is_ok(), "{profile}");
        }
    }

    /// An OPT in `namespace` with one `C_PRIMITIVE_OBJECT` holding `item`.
    fn primitive(namespace: &str, item: &str) -> String {
        format!(
            "<template xmlns=\"{namespace}\" \
             xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"><definition><attributes>\
             <children xsi:type=\"C_PRIMITIVE_OBJECT\"><rm_type_name>STRING</rm_type_name>\
             <node_id/>{item}</children></attributes></definition></template>"
        )
    }

    #[test]
    fn a_missing_item_is_refused_in_v2_under_development() {
        let path = refused_path(&primitive(V2, ""));
        assert_eq!(path, "/template/definition/attributes/children");
    }

    #[test]
    fn a_missing_item_is_accepted_where_the_schema_allows_it() {
        for (namespace, profile) in [
            (V1, SpecProfile::Development),
            (V1, SpecProfile::Stable),
            (V2, SpecProfile::Stable),
        ] {
            let xml = primitive(namespace, "");
            assert!(
                validate_opt_v2_schema(&xml, profile).is_ok(),
                "{namespace} {profile}"
            );
        }
    }

    #[test]
    fn a_present_item_is_accepted() {
        for item in [
            "<item xsi:type=\"C_STRING\"/>",
            "<item xsi:type=\"C_STRING\"><list>a</list></item>",
        ] {
            let xml = primitive(V2, item);
            assert!(validate_opt_v2_schema(&xml, SpecProfile::Development).is_ok());
        }
    }

    /// An ordinal constraint whose symbol carries `formatting`.
    fn formatted(namespace: &str, formatting: &str) -> String {
        opt(namespace, "C_DV_ORDINAL", "list", None, None).replacen(
            "<symbol>",
            &format!("<symbol>{formatting}"),
            1,
        )
    }

    #[test]
    fn an_empty_formatting_is_refused_in_v2_under_both_profiles() {
        for formatting in ["<formatting/>", "<formatting></formatting>"] {
            let xml = formatted(V2, formatting);
            for profile in [SpecProfile::Development, SpecProfile::Stable] {
                let Err(ServiceError::Unprocessable { violation, .. }) =
                    validate_opt_v2_schema(&xml, profile)
                else {
                    panic!("{profile}: {formatting} must be refused");
                };
                let path = violation.path().unwrap_or_default();
                assert!(path.ends_with("/list/symbol/formatting"), "{path}");
            }
        }
    }

    #[test]
    fn a_formatting_the_schema_allows_is_accepted() {
        for xml in [
            formatted(V1, "<formatting/>"),
            formatted(V2, "<formatting>plain</formatting>"),
        ] {
            assert!(validate_opt_v2_schema(&xml, SpecProfile::Development).is_ok());
        }
    }

    #[test]
    fn an_old_type_outside_an_ordinal_constraint_is_not_this_rule() {
        let xml = opt(
            V2,
            "C_DV_QUANTITY",
            "list",
            Some("DV_ORDINAL"),
            Some("DV_CODED_TEXT"),
        );
        assert!(validate_opt_v2_schema(&xml, SpecProfile::Development).is_ok());
    }
}
