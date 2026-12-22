// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the names of the generated constraint models rest on: the variants of
//! a facet enum and the shapes of a choice content model.

use std::collections::{BTreeMap, BTreeSet};

use crate::load::xsd::{XsdElem, XsdEnumFacet, XsdModel, XsdSimpleType, XsdType};
use crate::load::xsd_files::declared_names;
use crate::render::naming;

/// One variant of an enum generated from an `xs:union`: values of its members
/// that name one thing.
struct UnionVariant {
    ident: &'static str,
    /// The value written.
    writes: &'static str,
    /// The other values read as this variant.
    also_reads: &'static [&'static str],
}

/// The variants of each `xs:union` of enumerations.
///
/// NOTE: ITS-XML `AM/Release-1.4/Archetype.xsd`, `VALIDITY_KIND_AOM14`: 1001,
/// 1002 and 1003 are mandatory, optional and disallowed, `prohibited` is the
/// BASE word for the last, and both published schemas accept the codes.
const UNION_VARIANTS: &[(&str, &[UnionVariant])] = &[(
    "VALIDITY_KIND_AOM14",
    &[
        UnionVariant {
            ident: "Mandatory",
            writes: "1001",
            also_reads: &["mandatory"],
        },
        UnionVariant {
            ident: "Optional",
            writes: "1002",
            also_reads: &["optional"],
        },
        UnionVariant {
            ident: "Disallowed",
            writes: "1003",
            also_reads: &["prohibited", "disallowed"],
        },
    ],
)];

/// The shape each branch of a choice content model takes, as
/// `(variant, spec name)`: a type of the closure with those elements, or a
/// name for the branch itself.
///
/// NOTE: ITS-XML `AM/Release-1.4/OpenehrProfile.xsd`, `ORDINAL_SYMBOL`: the
/// `DV_CODED_TEXT` shape with an optional `value`, or a bare `CODE_PHRASE`.
const CHOICE_SHAPES: &[(&str, &[(&str, &str)])] = &[(
    "ORDINAL_SYMBOL",
    &[
        ("CodedText", "ORDINAL_SYMBOL_CODED_TEXT"),
        ("CodePhrase", "CODE_PHRASE"),
    ],
)];

/// Loads the closure a target is generated from: every schema type it reads,
/// with the branches of each choice content model named. A closure that
/// includes RM and BASE documents keeps only the types its `AM` ones lead to.
/// `older` is the closure of an earlier namespace the same model reads, empty
/// for none ([`admit_older`]).
///
/// # Errors
/// A schema file that cannot be read or resolved, or an unnamed choice.
pub(crate) fn load_closure(
    files: &[std::path::PathBuf],
    older: &[std::path::PathBuf],
) -> Result<XsdModel, String> {
    let mut xsd = XsdModel::parse_files(files)?;
    let own = declared_names(files, "AM")?;
    if !own.is_empty() {
        xsd.retain_reachable(&own);
    }
    name_choice_shapes(&mut xsd)?;
    if !older.is_empty() {
        admit_older(&mut xsd, &XsdModel::parse_files(older)?);
    }
    Ok(xsd)
}

/// The type an earlier schema gives the place of a [`CHOICE_SHAPES`] branch.
///
/// NOTE: ITS-XML Release-1.0.2 `BaseTypes.xsd`, `DV_ORDINAL`: `symbol` is a
/// `DV_CODED_TEXT`.
const OLDER_SHAPES: &[(&str, &str)] = &[("ORDINAL_SYMBOL_CODED_TEXT", "DV_CODED_TEXT")];

/// Lets `xsd` read what `older` allows in the elements both declare: one that
/// may be absent there is optional, and a text that may be empty there may be
/// empty. A document is valid by the schema of its own namespace, and one
/// model reads both.
fn admit_older(xsd: &mut XsdModel, older: &XsdModel) {
    let XsdModel {
        types,
        simple_types,
        ..
    } = xsd;
    for ty in types.values_mut() {
        let name = OLDER_SHAPES
            .iter()
            .find(|(shape, _)| *shape == ty.name)
            .map_or(ty.name.as_str(), |(_, older)| *older);
        let declared = older.flattened(name).1;
        for element in &mut ty.elements {
            let Some(before) = declared.iter().find(|e| e.name == element.name) else {
                continue;
            };
            element.optional |= before.optional;
            let refuses_empty = |types: &BTreeMap<String, XsdSimpleType>, name: &str| {
                types.get(name).is_some_and(|t| t.refuses_empty)
            };
            if refuses_empty(simple_types, &element.type_name)
                && !refuses_empty(&older.simple_types, &before.type_name)
            {
                element.type_name.clone_from(&before.type_name);
            }
        }
    }
}

/// Gives every branch of a choice content model its type, adding the branches
/// that are no type of the closure.
///
/// # Errors
/// A choice [`CHOICE_SHAPES`] does not name, or a branch whose elements differ
/// from those of the closure type it is said to be.
fn name_choice_shapes(xsd: &mut XsdModel) -> Result<(), String> {
    let choices: Vec<(String, Vec<Vec<XsdElem>>)> = xsd
        .types
        .values()
        .filter(|t| !t.alternatives.is_empty())
        .map(|t| (t.name.clone(), t.alternatives.clone()))
        .collect();
    for (name, branches) in choices {
        let shapes = choice_shapes(&name)
            .filter(|s| s.len() == branches.len())
            .ok_or_else(|| {
                format!("complexType {name:?}: its choice of shapes is not in CHOICE_SHAPES")
            })?;
        for ((_, shape), elements) in shapes.iter().zip(branches) {
            if xsd.types.contains_key(*shape) {
                let declared = xsd.flattened(shape).1;
                let same = declared.len() == elements.len()
                    && declared
                        .iter()
                        .zip(&elements)
                        .all(|(a, b)| a.name == b.name && a.type_name == b.type_name);
                if !same {
                    return Err(format!(
                        "complexType {name:?}: a branch is not the shape of {shape}"
                    ));
                }
                continue;
            }
            xsd.types.insert(
                (*shape).to_owned(),
                XsdType {
                    name: (*shape).to_owned(),
                    is_abstract: false,
                    base: None,
                    attributes: Vec::new(),
                    elements,
                    alternatives: Vec::new(),
                },
            );
        }
    }
    Ok(())
}

/// The shapes [`CHOICE_SHAPES`] gives the choice content model of `spec`.
pub(super) fn choice_shapes(spec: &str) -> Option<&'static [(&'static str, &'static str)]> {
    CHOICE_SHAPES
        .iter()
        .find(|(name, _)| *name == spec)
        .map(|(_, shapes)| *shapes)
}

/// One variant of a generated facet enum: the value it writes and every facet
/// it is read from.
pub(super) struct FacetVariant<'a> {
    pub(super) ident: String,
    pub(super) writes: &'a XsdEnumFacet,
    pub(super) reads: Vec<&'a XsdEnumFacet>,
}

/// The variants of one faceted simple type: one per facet, or for a union the
/// [`UNION_VARIANTS`] ones.
///
/// # Panics
/// When two facets name one variant, or a union's facets are not exactly the
/// values its [`UNION_VARIANTS`] entry lists.
pub(super) fn facet_variants(st: &XsdSimpleType) -> Vec<FacetVariant<'_>> {
    let variants: Vec<FacetVariant<'_>> = if st.members.is_empty() {
        st.enumerations
            .iter()
            .map(|f| FacetVariant {
                ident: facet_variant_ident(f),
                writes: f,
                reads: vec![f],
            })
            .collect()
    } else {
        union_facet_variants(st)
    };
    let mut seen = BTreeSet::new();
    for v in &variants {
        assert!(
            seen.insert(v.ident.clone()),
            "xs:simpleType {:?}: two xs:enumeration facets name the same Rust variant \
             {:?} (facet value {:?}) — the schema's own facet ids no longer \
             distinguish its values",
            st.name,
            v.ident,
            v.writes.value
        );
    }
    variants
}

/// The variants of a union of enumerations, checked against its facets.
///
/// # Panics
/// When the facets are not exactly the values the [`UNION_VARIANTS`] entry
/// lists.
fn union_facet_variants(st: &XsdSimpleType) -> Vec<FacetVariant<'_>> {
    let entry = UNION_VARIANTS
        .iter()
        .find(|(name, _)| *name == st.name)
        .map_or(&[][..], |(_, variants)| *variants);
    let listed: BTreeSet<&str> = entry
        .iter()
        .flat_map(|v| std::iter::once(v.writes).chain(v.also_reads.iter().copied()))
        .collect();
    let declared: BTreeSet<&str> = st.enumerations.iter().map(|f| f.value.as_str()).collect();
    assert!(
        listed == declared,
        "xs:union {:?} declares {declared:?}, UNION_VARIANTS lists {listed:?}",
        st.name
    );
    entry
        .iter()
        .filter_map(|v| {
            let facet = |value: &str| st.enumerations.iter().find(|f| f.value == value);
            let writes = facet(v.writes)?;
            let mut reads = vec![writes];
            reads.extend(v.also_reads.iter().filter_map(|value| facet(value)));
            Some(FacetVariant {
                ident: v.ident.to_owned(),
                writes,
                reads,
            })
        })
        .collect()
}

/// The Rust variant identifier for one `xs:enumeration` facet: its `id`
/// annotation, else its value.
fn facet_variant_ident(facet: &XsdEnumFacet) -> String {
    let source = facet.id.clone().unwrap_or_else(|| {
        let sanitized: String = facet
            .value
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        if sanitized.starts_with(|c: char| c.is_ascii_alphabetic()) {
            sanitized
        } else {
            format!("v_{sanitized}")
        }
    });
    naming::type_name(&source)
}
