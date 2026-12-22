// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The XSD-driven constraint-model emitter: a typed Rust model and
//! canonical-XML `ToXml`/`FromXml` impls for each vendored archetype-family
//! XSD closure ([`ModelTarget`]):
//!
//! | target | subcommand | closure | root |
//! |---|---|---|---|
//! | `opt14` | `emit-opt` | `Template.xsd` + includes | `<template>` = `OPERATIONAL_TEMPLATE` |
//! | `aom2` | `emit-aom2` | `P_Archetype.xsd` + includes | `<archetype>` = `P_AUTHORED_ARCHETYPE` |
//! | `aom2_model` | `emit-aom2` | `Archetype.xsd` + includes | `<archetype>` = `AUTHORED_ARCHETYPE` |
//!
//! A complexType `openehr-base`/`openehr-rm` export resolves to that crate;
//! every other is generated. An `xs:enumeration` simple type is a closed enum,
//! and a content model that is a choice of shapes an enum over them.
//!
//! NOTE: `opt14` regenerates the AOM 1.4 `C_*` tree beside `openehr-am::v1_4`,
//! since the OPT-XML shape and the AOM 1.4 BMM are not structurally
//! reconcilable; `crates/openehr-its/tests/opt14_v1_4_divergence.rs` tracks it.

use crate::load::xsd::{XsdElem, XsdEnumFacet, XsdModel, XsdSimpleType, XsdType, declared_names};
use crate::plan::{XmlField, XmlType, XmlVariant};
use crate::render::emit_xml::{XmlShapes, emit_from_xml, emit_to_xml};
use crate::render::naming;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// The Rust module path the OPT model's generated types live at, the defining
/// `types` module.
pub(crate) const OPT_PRELUDE: &str = "crate::opt14::types";

/// The Rust module path the AOM2 persistent-form model's generated types live at.
pub(crate) const AOM2_PRELUDE: &str = "crate::aom2::types";

/// The Rust module path the AOM2 model-form model's generated types live at.
pub(crate) const AOM2_MODEL_PRELUDE: &str = "crate::aom2_model::types";

/// The `opt14` emission target (OPT 1.4 operational templates).
pub(crate) static OPT_TARGET: ModelTarget = ModelTarget {
    generator: "emit-opt",
    prelude: OPT_PRELUDE,
    types_subject: "OPT 1.4 operational templates",
    impls_subject: "OPT 1.4",
    type_label: "AOM/OPT",
    field_label: "OPT",
    schema: "the ITS-XML OPT 1.4 schemas (Template.xsd, OpenehrProfile.xsd, Archetype.xsd)",
};

/// The `aom2` emission target (the AOM2 persistent form, `P_Archetype.xsd`).
pub(crate) static AOM2_TARGET: ModelTarget = ModelTarget {
    generator: "emit-aom2",
    prelude: AOM2_PRELUDE,
    types_subject: "AOM2 persistent-form archetypes",
    impls_subject: "AOM2 persistent-form archetype",
    type_label: "AOM2 persistent-form",
    field_label: "AOM2 persistent-form",
    schema: "the ITS-XML AOM2 persistent-form schemas (P_Archetype.xsd)",
};

/// The `aom2_model` emission target (the AOM2 model form, `Archetype.xsd`).
pub(crate) static AOM2_MODEL_TARGET: ModelTarget = ModelTarget {
    generator: "emit-aom2",
    prelude: AOM2_MODEL_PRELUDE,
    types_subject: "AOM2 model-form archetypes",
    impls_subject: "AOM2 model-form archetype",
    type_label: "AOM2 model-form",
    field_label: "AOM2 model-form",
    schema: "the ITS-XML AOM2 model-form schemas (Archetype.xsd)",
};

/// Resource-metadata types generated from the OPT XSD shape, whose optionality
/// differs from the BMM (`RESOURCE_DESCRIPTION.parent_resource` is
/// `minOccurs="0"` in the XSD); the OPT XSD governs OPT documents.
const FORCE_GENERATE: &[&str] = &[
    "AUTHORED_RESOURCE",
    "RESOURCE_DESCRIPTION",
    "RESOURCE_DESCRIPTION_ITEM",
    "TRANSLATION_DETAILS",
];

/// The XSD `simpleContent` helper (`<x id="k">v</x>`) emitted as an
/// `IndexMap<String, String>` field.
///
/// NOTE: the XSD models it as an ordered `sequence`, so document order is kept
/// on re-serialization; a duplicate `id` collapses last-wins.
const STRING_DICT_ITEM: &str = "StringDictionaryItem";

/// OPT-envelope sections carried as the verbatim XML subtree
/// (`crate::xml::runtime::XmlAny`).
///
/// `T_VIEW` holds an anonymous inline complexType of presentation hints only.
const OPAQUE_TYPES: &[&str] = &["T_VIEW"];

/// A default for an XSD-mandatory field that real OPT exports omit:
/// `node_id`/`purpose` empty, `occurrences`/`existence` `0..1`.
///
/// NOTE: no openEHR spec governs non-conformant input: our own design; a
/// defaulted `0..1` must never be trusted for a multiplicity check.
///
/// Matched on field name and XSD type, since `occurrences` is a
/// `MultiplicityInterval` in the AOM2 closure.
fn lenient_default(field_name: &str, type_name: &str, prelude: &str) -> Option<String> {
    match (field_name, type_name) {
        // Differential `<constraints>` nodes may carry only `default_value` and
        // `differential_path`.
        ("node_id" | "purpose" | "rm_type_name", "xs:string") => Some("String::new()".to_owned()),
        ("occurrences" | "existence", "IntervalOfInteger") => Some(format!(
            "{prelude}::Intervalofinteger {{ \
             lower_included: Some(true), upper_included: Some(true), \
             lower_unbounded: false, upper_unbounded: false, \
             lower: Some(0), upper: Some(1) }}"
        )),
        _ => None,
    }
}

/// The Rust name of the error a refusing facet reader returns, one per module.
const FACET_ERROR: &str = "UnknownFacetValue";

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
///
/// # Errors
/// A schema file that cannot be read or resolved, or an unnamed choice.
pub(crate) fn load_closure(files: &[std::path::PathBuf]) -> Result<XsdModel, String> {
    let mut xsd = XsdModel::parse_files(files)?;
    let own = declared_names(files, "AM")?;
    if !own.is_empty() {
        xsd.retain_reachable(&own);
    }
    name_choice_shapes(&mut xsd)?;
    Ok(xsd)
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
fn choice_shapes(spec: &str) -> Option<&'static [(&'static str, &'static str)]> {
    CHOICE_SHAPES
        .iter()
        .find(|(name, _)| *name == spec)
        .map(|(_, shapes)| *shapes)
}

/// One variant of a generated facet enum: the value it writes and every facet
/// it is read from.
struct FacetVariant<'a> {
    ident: String,
    writes: &'a XsdEnumFacet,
    reads: Vec<&'a XsdEnumFacet>,
}

/// The variants of one faceted simple type: one per facet, or for a union the
/// [`UNION_VARIANTS`] ones.
///
/// # Panics
/// When two facets name one variant, or a union's facets are not exactly the
/// values its [`UNION_VARIANTS`] entry lists.
fn facet_variants(st: &XsdSimpleType) -> Vec<FacetVariant<'_>> {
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

/// A Rust string literal (including the quotes) carrying `s` verbatim.
fn rust_str_literal(s: &str) -> String {
    let escaped = s.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

/// The generic RM types, whose schema slots are filled with any `DV_ORDERED`.
///
/// NOTE: ITS-XML `RM/Release-1.1.0/DataTypes.xsd`: `DV_INTERVAL.lower` and
/// `upper` are typed `DV_ORDERED`, and `REFERENCE_RANGE.range` `DV_INTERVAL`.
const ORDERED_GENERICS: &[&str] = &["DV_INTERVAL", "REFERENCE_RANGE"];

/// How a referenced XSD type name resolves for a generated field.
enum Resolved {
    /// A Rust primitive (`String`/`bool`/`i32`/`i64`/`f64`).
    Primitive(&'static str),
    /// `xs:anyType`/`xs:anySimpleType`/anonymous-inline → the verbatim XML subtree
    /// carrier `crate::xml::runtime::XmlAny`.
    ///
    /// NOTE: `AM aom14 §EXPR_LEAF Class` types `item: Any`, so these slots are open.
    Any,
    /// A repeated `StringDictionaryItem` element group → order-preserving
    /// `IndexMap<String,String>` (target `OrderedDict`).
    Hash,
    /// A type emitted by `openehr-base` — the full generation-module type path.
    Base(String),
    /// A type emitted by `openehr-rm` — the full generation-module type path.
    Rm(String),
    /// A generated `opt14` type; the flag is `true` when it is a generated enum
    /// (a polymorphic slot), which single-valued fields must `Box` to stay sized.
    Gen(String, bool),
    /// A named `xs:simpleType` whose `xs:restriction` declares `xs:enumeration`
    /// facets → the generated fieldless enum over that closed value space.
    Facet(String),
}

/// What varies between the XSD-driven closures (`opt14`, `aom2`,
/// `aom2_model`).
pub(crate) struct ModelTarget {
    /// The `openehr-codegen` subcommand that regenerates the target, named in
    /// every `// @generated` banner.
    pub(crate) generator: &'static str,
    /// The `openehr-its` module path the emitted types live at
    /// (e.g. [`OPT_PRELUDE`]).
    pub(crate) prelude: &'static str,
    /// What `types.rs` is a model OF ("OPT 1.4 operational templates").
    pub(crate) types_subject: &'static str,
    /// The model name used in the `impls.rs` title ("OPT 1.4").
    pub(crate) impls_subject: &'static str,
    /// The spec-family label substituted into a per-type doc comment: "AOM/OPT"
    /// yields `openEHR AOM/OPT <spec name>.`
    pub(crate) type_label: &'static str,
    /// The spec-family label substituted into a per-field doc comment: "OPT"
    /// yields `… attribute/element of the OPT <spec name> XSD type.`
    pub(crate) field_label: &'static str,
    /// The schema closure the target is generated from, named in the refusal
    /// of an `xsi:type` the closure does not define.
    pub(crate) schema: &'static str,
}

/// The generate/resolve model for one XSD closure.
pub(crate) struct OptModel<'a> {
    xsd: &'a XsdModel,
    /// Spec class name → full generation-module path, per dependency crate.
    base_paths: &'a BTreeMap<String, String>,
    rm_paths: &'a BTreeMap<String, String>,
    /// Concrete + abstract complexTypes we generate (spec names).
    generate: BTreeSet<String>,
    /// The subset of `generate` that are abstract polymorphic slots → enums.
    enum_specs: BTreeSet<String>,
    /// The emission target's identity (module path, banners, doc labels).
    target: &'static ModelTarget,
}

/// A generated field: the `emit_xml` [`XmlField`] plus the Rust type for its
/// struct-field declaration (which `emit_xml`'s impls then infer against).
struct OptField {
    xml: XmlField,
    decl_type: String,
}

impl<'a> OptModel<'a> {
    /// Build the model from the parsed XSD closure and the base/rm
    /// spec-name → module-path maps.
    #[must_use]
    pub(crate) fn new(
        xsd: &'a XsdModel,
        base_paths: &'a BTreeMap<String, String>,
        rm_paths: &'a BTreeMap<String, String>,
        target: &'static ModelTarget,
    ) -> Self {
        let generate: BTreeSet<String> = xsd
            .types
            .keys()
            .filter(|n| {
                n.as_str() != STRING_DICT_ITEM
                    && !OPAQUE_TYPES.contains(&n.as_str())
                    && (FORCE_GENERATE.contains(&n.as_str())
                        || (!base_paths.contains_key(*n) && !rm_paths.contains_key(*n)))
            })
            .cloned()
            .collect();
        let enum_specs: BTreeSet<String> = generate
            .iter()
            .filter(|n| {
                xsd.types.get(*n).is_some_and(|t| t.is_abstract) && !xsd.descendants(n).is_empty()
            })
            .cloned()
            .collect();
        Self {
            xsd,
            base_paths,
            rm_paths,
            generate,
            enum_specs,
            target,
        }
    }

    /// Resolve an XSD type name (element/attribute `type`) to a Rust binding.
    fn resolve(&self, type_name: &str) -> Resolved {
        if type_name.is_empty() {
            return Resolved::Any; // anonymous inline complexType
        }
        if type_name == STRING_DICT_ITEM {
            return Resolved::Hash;
        }
        if OPAQUE_TYPES.contains(&type_name) {
            return Resolved::Any; // the differential/presentation envelope, carried verbatim
        }
        // XSD-namespace primitive (`xs:` / `xsd:`).
        if let Some(local) = type_name
            .strip_prefix("xs:")
            .or_else(|| type_name.strip_prefix("xsd:"))
        {
            return Self::xs_primitive(local);
        }
        if self.xsd.types.contains_key(type_name) {
            let rust = naming::type_name(type_name);
            // A generated type wins over the base/rm resolution (the FORCE_GENERATE
            // resource types live in both sets — the generated one is authoritative).
            if self.generate.contains(type_name) {
                return Resolved::Gen(rust, self.enum_specs.contains(type_name));
            }
            if let Some(path) = self.base_paths.get(type_name) {
                return Resolved::Base(format!("{path}::{rust}"));
            }
            if let Some(path) = self.rm_paths.get(type_name) {
                let argument = ORDERED_GENERICS
                    .contains(&type_name)
                    .then(|| self.rm_paths.get("DV_ORDERED"))
                    .flatten()
                    .map_or_else(String::new, |p| format!("<{p}::DvOrdered>"));
                return Resolved::Rm(format!("{path}::{rust}{argument}"));
            }
        }
        // An `xs:enumeration`-faceted simple type is a closed value space.
        if self
            .xsd
            .simple_types
            .get(type_name)
            .is_some_and(|t| !t.enumerations.is_empty())
        {
            return Resolved::Facet(naming::type_name(type_name));
        }
        // Other simple types carry lexical facets only: text.
        Resolved::Primitive("String")
    }

    /// Map an `xs:`-local primitive to a Rust type.
    fn xs_primitive(local: &str) -> Resolved {
        match local {
            "anyType" | "anySimpleType" => Resolved::Any,
            "boolean" => Resolved::Primitive("bool"),
            "int" | "integer" | "nonNegativeInteger" | "positiveInteger" | "short" => {
                Resolved::Primitive("i32")
            }
            "long" => Resolved::Primitive("i64"),
            "decimal" | "double" | "float" => Resolved::Primitive("f64"),
            // string, token, normalizedString, anyURI, base64Binary, dateTime, …
            _ => Resolved::Primitive("String"),
        }
    }

    /// The unwrapped Rust type text + the declared-slot spec name (for the
    /// `xsi:type`-suppression `declared` argument).
    fn base_decl(res: &Resolved, raw_spec: &str) -> (String, String) {
        match res {
            Resolved::Primitive(p) => ((*p).to_string(), String::new()),
            // A simple type is never a complexType, so it never carries an
            // `xsi:type`: the declared slot is empty, as for a primitive.
            Resolved::Facet(n) => (n.clone(), String::new()),
            Resolved::Any => ("crate::xml::runtime::XmlAny".to_string(), String::new()),
            Resolved::Hash => (
                "indexmap::IndexMap<String, String>".to_string(),
                String::new(),
            ),
            Resolved::Base(n) | Resolved::Rm(n) | Resolved::Gen(n, _) => {
                (n.clone(), raw_spec.to_string())
            }
        }
    }

    /// The flattened fields (attributes then elements, ancestor-first) of a
    /// concrete generated type.
    fn fields(&self, spec: &str) -> Vec<OptField> {
        let (attrs, elems) = self.xsd.flattened(spec);
        let mut out = Vec::new();
        for a in &attrs {
            let rust_name = naming::field_ident(&a.name);
            let decl_type = if a.required {
                "String".to_string()
            } else {
                "Option<String>".to_string()
            };
            out.push(OptField {
                xml: XmlField {
                    wire_name: a.name.clone(),
                    rust_name,
                    optional: !a.required,
                    multiple: false,
                    target: String::new(),
                    map_value: None,
                    default: None,
                    nonempty: false,
                },
                decl_type,
            });
        }
        // A fixed element says nothing: the reader checks its value.
        for e in elems.iter().filter(|e| e.fixed.is_none()) {
            out.push(self.element_field(e));
        }
        out
    }

    /// One element's generated field: its declared Rust type and its XML view; a
    /// single reference to a generated enum is boxed, since those slots recurse.
    fn element_field(&self, e: &XsdElem) -> OptField {
        let res = self.resolve(&e.type_name);
        let rust_name = naming::field_ident(&e.name);
        let (base, target) = Self::base_decl(&res, &e.type_name);

        if matches!(res, Resolved::Hash) {
            return Self::hash_field(e, rust_name, base);
        }

        let inner = if !e.multiple && matches!(res, Resolved::Gen(_, true)) {
            format!("Box<{base}>")
        } else {
            base
        };
        OptField {
            xml: XmlField {
                wire_name: e.name.clone(),
                rust_name,
                optional: e.optional && !e.multiple,
                multiple: e.multiple,
                target,
                map_value: None,
                default: self.scalar_default(e, &res),
                nonempty: false,
            },
            decl_type: Self::declared_type(e, inner),
        }
    }

    /// The generated field for an `xs:anyType` hash element: a string map,
    /// never boxed and never defaulted.
    fn hash_field(e: &XsdElem, rust_name: String, base: String) -> OptField {
        let decl_type = if e.optional {
            format!("Option<{base}>")
        } else {
            base
        };
        OptField {
            xml: XmlField {
                wire_name: e.name.clone(),
                rust_name,
                optional: e.optional,
                multiple: false,
                target: "OrderedDict".to_string(),
                map_value: Some("String".to_string()),
                default: None,
                nonempty: false,
            },
            decl_type,
        }
    }

    /// Wraps an element's inner type in the container its XSD multiplicity and
    /// optionality call for.
    fn declared_type(e: &XsdElem, inner: String) -> String {
        if e.multiple {
            format!("Vec<{inner}>")
        } else if e.optional {
            format!("Option<{inner}>")
        } else {
            inner
        }
    }

    /// The wire default for a mandatory scalar element, if it has one: `false` for
    /// a bool, else [`lenient_default`].
    fn scalar_default(&self, e: &XsdElem, res: &Resolved) -> Option<String> {
        if e.optional || e.multiple {
            return None;
        }
        if matches!(res, Resolved::Primitive("bool")) {
            return Some("false".to_string());
        }
        lenient_default(&e.name, &e.type_name, self.target.prelude)
    }

    /// The closure's `xs:enumeration`-faceted simple types, name-ordered.
    fn facet_types(&self) -> Vec<&'a XsdSimpleType> {
        self.xsd
            .simple_types
            .values()
            .filter(|t| !t.enumerations.is_empty())
            .collect()
    }

    /// Every generated struct's fields as `(wire name, declared Rust type)`, keyed
    /// by spec name.
    #[must_use]
    pub(crate) fn declared_field_types(&self) -> BTreeMap<String, Vec<(String, String)>> {
        self.generate
            .iter()
            .filter(|spec| !self.enum_specs.contains(*spec))
            .map(|spec| {
                let fields = self
                    .fields(spec)
                    .into_iter()
                    .map(|f| (f.xml.wire_name, f.decl_type))
                    .collect();
                (spec.clone(), fields)
            })
            .collect()
    }

    /// Emits the fieldless enum for one faceted simple type, refusing a value
    /// outside the set (<https://www.w3.org/TR/xmlschema11-2/#rf-enumeration>).
    fn emit_facet_enum(&self, b: &mut String, st: &XsdSimpleType) {
        let rust = naming::type_name(&st.name);
        let variants = facet_variants(st);
        let restricts = if st.members.is_empty() {
            format!("restricting `{}`", st.base)
        } else {
            format!("joining `{}` and further values", st.members.join("`, `"))
        };
        let _ = write!(
            b,
            "/// openEHR {} `{}` — an `xs:enumeration`-faceted XSD simple type\n\
             /// {restricts}.\n\
             ///\n\
             /// The wire form is the facet value verbatim; text outside the declared set\n\
             /// is refused by [`{rust}::from_wire`].\n\
             #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]\n\
             pub enum {rust} {{\n",
            self.target.type_label, st.name
        );
        for FacetVariant {
            ident,
            writes: facet,
            reads,
        } in &variants
        {
            if let [_, also @ ..] = reads.as_slice()
                && !also.is_empty()
            {
                let also: Vec<String> = also.iter().map(|f| format!("`{}`", f.value)).collect();
                let _ = writeln!(
                    b,
                    "    /// The `{}` facet value, also read from {}.",
                    facet.value,
                    also.join(" and ")
                );
                let _ = writeln!(b, "    {ident},");
                continue;
            }
            match &facet.id {
                Some(id) => {
                    let _ = writeln!(
                        b,
                        "    /// The `{}` facet value (XSD facet id `{id}`).",
                        facet.value
                    );
                }
                None => {
                    let _ = writeln!(b, "    /// The `{}` facet value.", facet.value);
                }
            }
            let _ = writeln!(b, "    {ident},");
        }
        b.push_str("}\n\n");

        let _ = write!(
            b,
            "impl {rust} {{\n\
             /// Returns the `xs:enumeration` facet value this variant carries on the wire.\n\
             pub const fn as_wire(&self) -> &'static str {{\n\
             match self {{\n"
        );
        for v in &variants {
            let _ = writeln!(
                b,
                "Self::{} => {},",
                v.ident,
                rust_str_literal(&v.writes.value)
            );
        }
        b.push_str("}\n}\n\n");
        let _ = write!(
            b,
            "/// Parses one declared `xs:enumeration` facet value of `{}`.\n\
             ///\n\
             /// # Errors\n\
             /// Returns [`{FACET_ERROR}`] when `text` is outside the declared facet set.\n\
             pub fn from_wire(text: &str) -> Result<Self, {FACET_ERROR}> {{\n\
             match text {{\n",
            st.name
        );
        // A union's member types differ in whitespace handling, so its collapsing
        // values are matched trimmed and the others exactly.
        let is_union = !st.members.is_empty();
        let arms = |b: &mut String, collapsing: Option<bool>| {
            for v in &variants {
                for facet in v
                    .reads
                    .iter()
                    .filter(|f| collapsing.is_none_or(|c| f.collapses_whitespace == c))
                {
                    let _ = writeln!(
                        b,
                        "{} => Ok(Self::{}),",
                        rust_str_literal(&facet.value),
                        v.ident
                    );
                }
            }
        };
        arms(b, is_union.then_some(false));
        if is_union {
            b.push_str("_ => match text.trim() {\n");
            arms(b, Some(true));
        }
        let _ = write!(
            b,
            "_ => Err({FACET_ERROR} {{ simple_type: {}, value: text.to_owned() }}),\n\
             }}\n{}}}\n}}\n\n",
            rust_str_literal(&st.name),
            if is_union { "}\n" } else { "" }
        );
        let _ = write!(
            b,
            "impl std::fmt::Display for {rust} {{\n\
             fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {{\n\
             f.write_str(self.as_wire())\n}}\n}}\n\n"
        );
    }

    /// Emit the shared refusal error the facet readers return.
    fn emit_facet_error(b: &mut String) {
        let _ = write!(
            b,
            "/// Text outside the `xs:enumeration` facet set of one of this module's\n\
             /// generated XSD simple types.\n\
             #[derive(Debug, Clone, PartialEq, Eq)]\n\
             pub struct {FACET_ERROR} {{\n\
             /// The XSD simple type whose declared facet set refused the text.\n\
             pub simple_type: &'static str,\n\
             /// The refused text, verbatim as it appeared on the wire.\n\
             pub value: String,\n\
             }}\n\n\
             impl std::fmt::Display for {FACET_ERROR} {{\n\
             fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {{\n\
             write!(f, \"{{:?}} is not a declared xs:enumeration value of {{}}\", self.value, self.simple_type)\n\
             }}\n}}\n\n\
             impl std::error::Error for {FACET_ERROR} {{}}\n\n"
        );
    }

    /// Emit `ToXml`/`FromXml` for one faceted simple type's enum: the facet
    /// value as element text out, the refusing reader in.
    fn emit_facet_impls(&self, b: &mut String, st: &XsdSimpleType) {
        let rust = naming::type_name(&st.name);
        let prelude = self.target.prelude;
        let _ = write!(
            b,
            "impl crate::xml::runtime::ToXml for {prelude}::{rust} {{\n\
             fn write_xml(&self, w: &mut crate::xml::runtime::XmlWriter, tag: &str, _declared: Option<&str>) -> Result<(), crate::xml::runtime::XmlError> {{\n\
             w.write_text_element(tag, self.as_wire())\n}}\n}}\n\n"
        );
        let collapses =
            st.members.is_empty() && st.enumerations.iter().all(|f| f.collapses_whitespace);
        let read = if collapses {
            "__s.trim()"
        } else {
            "__s.as_str()"
        };
        let _ = write!(
            b,
            "impl crate::xml::runtime::FromXml for {prelude}::{rust} {{\n\
             fn from_xml(reader: &mut crate::xml::runtime::XmlReader, start: &crate::xml::runtime::StartTag) -> Result<Self, crate::xml::runtime::XmlError> {{\n\
             let __s = <::std::string::String as crate::xml::runtime::FromXml>::from_xml(reader, start)?;\n\
             {prelude}::{rust}::from_wire({read}).map_err(|__e| crate::xml::runtime::XmlError::parse_source({}, __e))\n\
             }}\n}}\n\n",
            rust_str_literal(&format!("element text of {}", st.name))
        );
    }

    /// The Rust type of one branch shape of a choice content model.
    fn shape_type(&self, shape: &str) -> String {
        Self::base_decl(&self.resolve(shape), shape).0
    }

    /// Emits `ToXml`/`FromXml` for a choice content model: the shape writes the
    /// element, and the first child says which shape is read. Each shape's own
    /// reader refuses the other's children, so the two cannot be mixed.
    fn emit_choice_impls(&self, b: &mut String, spec: &str, shapes: &[(&str, &str)]) {
        let rust = format!("{}::{}", self.target.prelude, naming::type_name(spec));
        let _ = write!(
            b,
            "impl crate::xml::runtime::ToXml for {rust} {{\n\
             fn write_xml(&self, w: &mut crate::xml::runtime::XmlWriter, tag: &str, _declared: Option<&str>) -> Result<(), crate::xml::runtime::XmlError> {{\n\
             match self {{\n"
        );
        for (ident, _) in shapes {
            let _ = writeln!(b, "Self::{ident}(v) => v.write_xml(w, tag, None),");
        }
        let _ = write!(
            b,
            "}}\n}}\n}}\n\n\
             impl crate::xml::runtime::FromXml for {rust} {{\n\
             fn from_xml(reader: &mut crate::xml::runtime::XmlReader, start: &crate::xml::runtime::StartTag) -> Result<Self, crate::xml::runtime::XmlError> {{\n\
             match reader.first_child_name()?.as_deref() {{\n"
        );
        // The first shape is the fallback, so its reader names what is wrong.
        for (ident, shape) in shapes.iter().skip(1) {
            let names: Vec<String> = self
                .xsd
                .flattened(shape)
                .1
                .iter()
                .map(|e| rust_str_literal(&e.name))
                .collect();
            let _ = writeln!(
                b,
                "Some({}) => Ok(Self::{ident}(crate::xml::runtime::FromXml::from_xml(reader, start)?)),",
                names.join(" | ")
            );
        }
        if let Some((ident, _)) = shapes.first() {
            let _ = writeln!(
                b,
                "_ => Ok(Self::{ident}(crate::xml::runtime::FromXml::from_xml(reader, start)?)),"
            );
        }
        b.push_str("}\n}\n}\n\n");
    }

    /// Build the [`XmlType`] for a generated spec (for the `emit_xml` impls).
    fn xml_type(&self, spec: &str) -> Option<XmlType> {
        self.xsd.types.get(spec)?;
        let rust = naming::type_name(spec);
        if self.enum_specs.contains(spec) {
            let descendants = self.xsd.descendants(spec);
            let variants = descendants
                .iter()
                .map(|d| XmlVariant {
                    ident: naming::type_name(d),
                })
                .collect();
            let dispatch = descendants
                .iter()
                .map(|d| (d.clone(), naming::type_name(d)))
                .collect();
            Some(XmlType::Enum {
                spec: spec.to_string(),
                rust,
                generics: Vec::new(),
                variants,
                dispatch,
            })
        } else {
            Some(XmlType::Struct {
                spec: spec.to_string(),
                rust,
                generics: Vec::new(),
                fields: self.fields(spec).into_iter().map(|f| f.xml).collect(),
            })
        }
    }

    /// Emit the type declarations (the target module's `types.rs`).
    #[must_use]
    pub(crate) fn emit_types(&self) -> String {
        let mut b = String::new();
        let _ = write!(
            b,
            "// @generated by openehr-codegen ({}) — DO NOT EDIT.\n\
             //! Typed Rust model for openEHR {}.\n\n",
            self.target.generator, self.target.types_subject
        );
        b.push_str(
            "#![allow(\n    \
             dead_code,\n    \
             non_snake_case,\n    \
             non_camel_case_types,\n    \
             clippy::all,\n    \
             clippy::pedantic,\n    \
             clippy::nursery,\n    \
             reason = \"mechanically generated model text: the XSD is emitted in \
             full under its own spec-owned element/attribute spellings, so naming, \
             style and dead-code lints do not apply — the hand-written runtime \
             carries the lint bar\"\n\
             )]\n\n",
        );
        // The faceted simple types first: they are the closure's leaf
        // vocabularies, and the structs below declare fields of them.
        let facets = self.facet_types();
        if !facets.is_empty() {
            Self::emit_facet_error(&mut b);
        }
        let generated_type_names: BTreeSet<String> =
            self.generate.iter().map(|s| naming::type_name(s)).collect();
        for st in facets {
            let rust = naming::type_name(&st.name);
            assert!(
                !generated_type_names.contains(&rust),
                "xs:simpleType {:?} and a complexType of this closure both emit the Rust type \
                 {rust:?}",
                st.name
            );
            self.emit_facet_enum(&mut b, st);
        }
        for spec in &self.generate {
            let Some(ty) = self.xsd.types.get(spec) else {
                continue;
            };
            let rust = naming::type_name(spec);
            let mut doc = format!("/// openEHR {} `{spec}`.\n", self.target.type_label);
            // An abstract complexType nothing derives from is a slot documents fill
            // (`C_ATTRIBUTE` in `Archetype.xsd`), so it emits as a plain struct.
            if ty.is_abstract && !self.enum_specs.contains(spec) {
                let _ = writeln!(
                    b,
                    "/// openEHR {} `{spec}`, abstract in the XSD with no concrete subtype here,\n\
                     /// so emitted as the shape a document presents at its slots.",
                    self.target.type_label
                );
                doc = String::new();
            }
            if let Some(shapes) = choice_shapes(spec) {
                b.push_str(&doc);
                b.push_str("#[derive(Debug, Clone, PartialEq)]\n");
                let _ = writeln!(b, "pub enum {rust} {{");
                for (ident, shape) in shapes {
                    let _ = writeln!(b, "    /// The `{shape}` shape of `{spec}`.");
                    let _ = writeln!(b, "    {ident}({}),", self.shape_type(shape));
                }
                b.push_str("}\n\n");
            } else if self.enum_specs.contains(spec) {
                let descendants = self.xsd.descendants(spec);
                b.push_str(&doc);
                // These are XML-only models (`ToXml`/`FromXml`); they carry no
                // serde — the types are plain data records parsed from XML.
                b.push_str("#[derive(Debug, Clone, PartialEq)]\n");
                let _ = writeln!(b, "pub enum {rust} {{");
                for d in &descendants {
                    let ident = naming::type_name(d);
                    // A variant is a public item `missing_docs` checks; the XSD
                    // carries no per-subtype prose, so name the subtype.
                    let _ = writeln!(
                        b,
                        "    /// The {} `{d}` subtype of `{spec}`.",
                        self.target.field_label
                    );
                    let _ = writeln!(b, "    {ident}({ident}),");
                }
                b.push_str("}\n\n");
            } else {
                b.push_str(&doc);
                b.push_str("#[derive(Debug, Clone, PartialEq)]\n");
                let _ = writeln!(b, "pub struct {rust} {{");
                for f in self.fields(spec) {
                    let _ = writeln!(
                        b,
                        "    /// The `{}` attribute/element of the {} `{spec}` XSD type.",
                        f.xml.wire_name, self.target.field_label
                    );
                    let _ = writeln!(b, "    pub {}: {},", f.xml.rust_name, f.decl_type);
                }
                b.push_str("}\n\n");
            }
        }
        b
    }

    /// Emit the `ToXml`/`FromXml` impls (the target module's `impls.rs`), reusing
    /// the `emit-xml` per-type emitters over the XSD-derived [`XmlType`]s.
    #[must_use]
    pub(crate) fn emit_impls(&self, unmatched: &mut Vec<(String, String)>) -> String {
        let mut b = String::new();
        let _ = write!(
            b,
            "// @generated by openehr-codegen ({}) — DO NOT EDIT.\n\
             //! Canonical-XML `ToXml`/`FromXml` impls for the {} model.\n\n",
            self.target.generator, self.target.impls_subject
        );
        b.push_str(
            "#![allow(\n    \
             non_snake_case,\n    \
             clippy::all,\n    \
             clippy::pedantic,\n    \
             clippy::nursery,\n    \
             unused_variables,\n    \
             unused_mut,\n    \
             unused_qualifications,\n    \
             unused_imports,\n    \
             reason = \"mechanically generated codec text: every runtime item is \
             named by its full path and every branch shape is emitted uniformly, \
             so style and unused-binding lints do not apply — the hand-written \
             runtime carries the lint bar\"\n\
             )]\n\
             use crate::xml::runtime::{ToXml, FromXml, XmlEvent, XmlError};\n\n",
        );
        for st in self.facet_types() {
            self.emit_facet_impls(&mut b, st);
        }
        for spec in &self.generate {
            if let Some(shapes) = choice_shapes(spec) {
                self.emit_choice_impls(&mut b, spec, shapes);
            } else if let Some(ty) = self.xml_type(spec) {
                emit_to_xml(
                    &mut b,
                    &ty,
                    self.target.prelude,
                    XmlShapes {
                        xsd: self.xsd,
                        order: None,
                    },
                    unmatched,
                );
                emit_from_xml(
                    &mut b,
                    &ty,
                    self.target.prelude,
                    self.xsd,
                    None,
                    self.target.schema,
                );
            }
        }
        b
    }
}

/// One `from_xml`/`to_xml` pair to emit for a generated XML module.
pub(crate) struct EntryPoint {
    /// Appended to `from_xml`/`to_xml` so several roots can coexist in one
    /// module (`""` for the primary pair).
    pub(crate) suffix: &'static str,
    /// The generated Rust type of the document root.
    pub(crate) root_rust: &'static str,
    /// The XML root element name.
    pub(crate) root_element: &'static str,
    /// Human phrase for the doc comment ("operational template").
    pub(crate) what: &'static str,
    /// The indefinite article for [`Self::root_rust`] ("an"/"a"), so the
    /// generated prose stays grammatical across roots.
    pub(crate) article: &'static str,
    /// The wire label used in the serialize doc ("OPT 1.4 XML").
    pub(crate) wire: &'static str,
    /// The spec/XSD type name, named in the module docs.
    pub(crate) spec_name: &'static str,
}

/// What a generated XML module's `mod.rs` should say and expose.
pub(crate) struct ModuleSpec {
    /// The `openehr-codegen` subcommand that produced it.
    pub(crate) generator: &'static str,
    /// The module's one-line `//!` title.
    pub(crate) title: &'static str,
    /// The document roots to expose.
    pub(crate) entry_points: &'static [EntryPoint],
    /// Extra `//!` paragraphs appended after the entry-point lines.
    pub(crate) notes: &'static [&'static str],
}

/// The `opt14/mod.rs` surface.
pub(crate) static OPT_MODULE: ModuleSpec = ModuleSpec {
    generator: "emit-opt",
    title: "openEHR OPT 1.4 operational-template model + canonical-XML codec.",
    entry_points: &[EntryPoint {
        suffix: "",
        root_rust: "OperationalTemplate",
        root_element: "template",
        what: "operational template",
        article: "an",
        wire: "OPT 1.4 XML",
        spec_name: "OPERATIONAL_TEMPLATE",
    }],
    notes: &[],
};

/// The `aom2/mod.rs` surface (the AOM2 persistent form).
pub(crate) static AOM2_MODULE: ModuleSpec = ModuleSpec {
    generator: "emit-aom2",
    title: "openEHR AOM2 persistent-form archetype model + canonical-XML codec.",
    entry_points: &[EntryPoint {
        suffix: "",
        root_rust: "PAuthoredArchetype",
        root_element: "archetype",
        what: "persistent-form AOM2 archetype",
        article: "a",
        wire: "AOM2 persistent-form archetype XML",
        spec_name: "P_AUTHORED_ARCHETYPE",
    }],
    notes: &[
        "This is the PERSISTENT (`P_AOM`) AOM2 serialization — `P_Archetype.xsd`, whose\n\
         own header calls it \"uses P_AOM types - much more space efficient\". It is the\n\
         form the bundle's 8 `AOM2/examples/*.xml` documents carry\n\
         (`xsi:schemaLocation=\"… ../P_Archetype.xsd\"`). The bundle's other archetype\n\
         serialization — the AOM model form — is [`crate::aom2_model`].",
    ],
};

/// The `aom2_model/mod.rs` surface (the AOM2 model form).
pub(crate) static AOM2_MODEL_MODULE: ModuleSpec = ModuleSpec {
    generator: "emit-aom2",
    title: "openEHR AOM2 model-form archetype model + canonical-XML codec.",
    entry_points: &[EntryPoint {
        suffix: "",
        root_rust: "AuthoredArchetype",
        root_element: "archetype",
        what: "model-form AOM2 archetype",
        article: "a",
        wire: "AOM2 model-form archetype XML",
        spec_name: "AUTHORED_ARCHETYPE",
    }],
    notes: &[
        "This is the AOM MODEL form — `Archetype.xsd`, whose own header calls it \"uses\n\
         AOM-like types - not space-efficient\": the AOM2 classes themselves\n\
         (`C_COMPLEX_OBJECT`, `C_ATTRIBUTE`, `ARCHETYPE_TERMINOLOGY`,\n\
         `MultiplicityInterval`), as opposed to the persistent `P_AOM` form in\n\
         [`crate::aom2`]. Both schemas declare the top-level element `<archetype>`, so\n\
         a document's ROOT TYPE — not its element name — decides which module reads it.",
        "Root type: `Archetype.xsd` declares\n\
         `<xs:element name=\"archetype\" type=\"ARCHETYPE\"/>`, but `ARCHETYPE` is\n\
         `abstract=\"true\"` and no complexType in the closure derives from it —\n\
         `AUTHORED_ARCHETYPE` extends `AUTHORED_RESOURCE` and re-uses the archetype body\n\
         through `<xs:group ref=\"ARCHETYPE\"/>` instead. `AUTHORED_ARCHETYPE` is\n\
         therefore the only instantiable archetype root the schema offers, and the entry\n\
         points here are typed to it; `Archetype` itself is not emitted, because an\n\
         abstract type with no concrete subtype can never appear on the wire.",
        "Corpus ceiling: openEHR publishes NO model-form instance documents. All 8\n\
         `AOM2/examples/*.xml` are persistent-form, `openEHR/adl-archetypes` publishes\n\
         ADL text only, and `specifications-ITS-XML` has no further branch to vendor. So\n\
         this codec is gated by construct → serialize → parse self-consistency\n\
         (`openehr-its` `tests/it/aom2_model_xml.rs`), not by an upstream corpus. That\n\
         ceiling is stated rather than implied.",
    ],
};

/// Emits a generated XML module's `mod.rs` with one `from_xml`/`to_xml` pair
/// per document root.
#[must_use]
pub(crate) fn emit_module(spec: &ModuleSpec) -> String {
    let mut b = String::new();
    let _ = writeln!(
        b,
        "// @generated by openehr-codegen ({}) — DO NOT EDIT.",
        spec.generator
    );
    let _ = writeln!(b, "//! {}", spec.title);
    let _ = writeln!(b, "//!");
    for e in spec.entry_points {
        let _ = writeln!(
            b,
            "//! Parse {} {} with [`from_xml{}`]; the root element is `<{}>` (`{}`).",
            e.article, e.what, e.suffix, e.root_element, e.spec_name
        );
    }
    for note in spec.notes {
        let _ = writeln!(b, "//!");
        for line in note.lines() {
            let _ = writeln!(b, "//! {line}");
        }
    }
    // `pub mod types`, never a glob re-export.
    let _ = writeln!(b, "\nmod impls;\npub mod types;");
    for e in spec.entry_points {
        let _ = writeln!(
            b,
            "\n/// Parse {} {} XML document into {} [`types::{}`].\n\
             ///\n\
             /// # Errors\n\
             /// Propagates canonical-XML parse errors, and refuses a root element other\n\
             /// than `<{}>`.\n\
             pub fn from_xml{}(xml: &str) -> Result<types::{}, crate::xml::runtime::XmlError> {{\n\
             crate::xml::runtime::from_xml_rooted(xml, \"{}\")\n\
             }}",
            e.article,
            e.what,
            e.article,
            e.root_rust,
            e.root_element,
            e.suffix,
            e.root_rust,
            e.root_element
        );
        let _ = writeln!(
            b,
            "\n/// Serialize {} [`types::{}`] back to {} (root `<{}>`,\n\
             /// `http://schemas.openehr.org/v1`).\n\
             ///\n\
             /// # Errors\n\
             /// Propagates canonical-XML serialization errors.\n\
             pub fn to_xml{}(value: &types::{}) -> Result<String, crate::xml::runtime::XmlError> {{\n\
             crate::xml::runtime::to_xml(value, \"{}\", crate::xml::runtime::Namespace::V1)\n\
             }}",
            e.article, e.root_rust, e.wire, e.root_element, e.suffix, e.root_rust, e.root_element
        );
    }
    b
}
