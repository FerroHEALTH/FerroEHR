// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Release-1.0.2 ordinal shape in a v2-namespace OPT, refused under the
//! `development` profile.
//!
//! SPECPR-492 retyped `C_DV_ORDINAL.list` and `assumed_value` as `ORDINAL`,
//! and those of `C_DV_SCALE` as `SCALE`, on `specifications-ITS-XML` `master`
//! (commit `2ecff13a`, `components/AM/Release-1.4/OpenehrProfile.xsd`), and
//! `components/AM/Release-1.4/README.adoc` §Ordinal and scale constraints
//! states the consequence: "`xsi:type="DV_ORDINAL"` or `xsi:type="DV_SCALE"`
//! on a `list` or `assumed_value` element, and `xsi:type="DV_CODED_TEXT"` on
//! a `symbol`, are no longer accepted". No ITS-XML release carries the change
//! yet, so the `stable` profile keeps the released schema, which accepts the
//! shape, and the v1 namespace (`Release-1.0.2`) is untouched.

use quick_xml::NsReader;
use quick_xml::events::{BytesStart, Event};
use quick_xml::name::ResolveResult;

use crate::config::profile::SpecProfile;
use crate::error::{ServiceError, Violation};

/// The namespace the AM 1.4 schema SPECPR-492 changed declares.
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

/// One open element: its local name and its `xsi:type`, prefix dropped.
struct Frame {
    name: String,
    xsi_type: Option<String>,
}

/// Refuses, under the `development` profile, a v2-namespace OPT whose ordinal
/// or scale constraint uses the Release-1.0.2 shape.
///
/// # Errors
///
/// [`ServiceError::Unprocessable`] (the upload answers `400`) naming the first
/// element that carries an old `xsi:type`, or describing the XML parse failure.
pub(crate) fn validate_opt_ordinal_shape(
    xml: &str,
    profile: SpecProfile,
) -> Result<(), ServiceError> {
    if profile != SpecProfile::Development {
        return Ok(());
    }
    let mut reader = NsReader::from_str(xml);
    let mut stack: Vec<Frame> = Vec::new();
    loop {
        let (namespace, event) = reader.read_resolved_event().map_err(malformed)?;
        let in_v2 = matches!(namespace, ResolveResult::Bound(ns) if ns.as_ref() == V2_NAMESPACE);
        let (start, open) = match event {
            Event::Start(start) => (start, true),
            Event::Empty(start) => (start, false),
            Event::End(_) => {
                stack.pop();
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
        };
        if let Some(old) = old_shape(&stack, &frame) {
            return Err(refusal(&stack, &frame.name, old));
        }
        if open {
            stack.push(frame);
        }
    }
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

fn refusal(stack: &[Frame], name: &str, old: &str) -> ServiceError {
    let path = stack
        .iter()
        .map(|frame| frame.name.as_str())
        .chain(std::iter::once(name))
        .fold(String::new(), |path, step| format!("{path}/{step}"));
    ServiceError::content_invalid(
        Violation::new(format!(
            "carries xsi:type=\"{old}\", which the development AM 1.4 schema no longer \
             accepts here (ITS-XML SPECPR-492: write the entry as an ORDINAL or SCALE \
             with no xsi:type)"
        ))
        .with_path(path),
    )
}

fn malformed(e: impl std::fmt::Display) -> ServiceError {
    ServiceError::content_invalid(Violation::new(format!(
        "operational template XML is malformed: {e}"
    )))
}

#[cfg(test)]
mod tests {
    use super::validate_opt_ordinal_shape;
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
        let typed = |t: Option<&str>| t.map(|t| format!(" xsi:type=\"{t}\"")).unwrap_or_default();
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
        match validate_opt_ordinal_shape(xml, SpecProfile::Development) {
            Err(ServiceError::Unprocessable { violation, .. }) => {
                violation.path().unwrap_or_default().to_owned()
            }
            other => panic!("expected the old ordinal shape to be refused, got {other:?}"),
        }
    }

    #[test]
    fn development_refuses_an_old_value_type_on_list_and_assumed_value() {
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
    fn development_refuses_a_coded_text_symbol() {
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
    fn development_accepts_the_new_shape() {
        for class in ["C_DV_ORDINAL", "C_DV_SCALE"] {
            let xml = opt(V2, class, "list", None, None);
            assert!(validate_opt_ordinal_shape(&xml, SpecProfile::Development).is_ok());
        }
    }

    #[test]
    fn stable_accepts_the_old_shape() {
        let xml = opt(
            V2,
            "C_DV_ORDINAL",
            "list",
            Some("DV_ORDINAL"),
            Some("DV_CODED_TEXT"),
        );
        assert!(validate_opt_ordinal_shape(&xml, SpecProfile::Stable).is_ok());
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
            assert!(
                validate_opt_ordinal_shape(&xml, profile).is_ok(),
                "{profile}"
            );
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
        assert!(validate_opt_ordinal_shape(&xml, SpecProfile::Development).is_ok());
    }
}
