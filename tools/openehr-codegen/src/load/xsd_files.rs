// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The conflict-free file set of each XSD closure the XML codegen reads.

use std::path::Path;

use super::xsd::local;

/// The RM *instance* XSD file basenames per lineage (order = merge order).
/// Excludes the OPT/AOM constraint schemas that redefine RM type names.
pub(crate) const RM_FILES_V1: &[&str] = &[
    "BaseTypes.xsd",
    "Structure.xsd",
    "Content.xsd",
    "Composition.xsd",
    "Version.xsd",
    "Extract.xsd",
    "Resource.xsd",
];

/// Resolve the v1 RM-instance file paths under the `ALL/` bundle dir.
#[must_use]
pub(crate) fn v1_files(all_dir: &Path) -> Vec<std::path::PathBuf> {
    RM_FILES_V1.iter().map(|f| all_dir.join(f)).collect()
}

/// The v1 `ALL/` files of the served RM closure, merged first.
///
/// `Extract.xsd` is excluded: its RM 1.0.2 `EXTRACT_ITEM` does not extend
/// `LOCATABLE`, so the extract family comes from [`RM_FILES_V2_SUPPLEMENT`].
pub(crate) const RM_FILES_V1_SERVED: &[&str] = &[
    "BaseTypes.xsd",
    "Structure.xsd",
    "Content.xsd",
    "Composition.xsd",
    "Version.xsd",
    "Resource.xsd",
];

/// The v2 (RM 1.1.0) schemas for the types the v1 `ALL/` bundle lacks (EHR,
/// demographic) or carries stale (extract), merged after the v1 core.
pub(crate) const RM_FILES_V2_SUPPLEMENT: &[&str] = &[
    "RM/Release-1.1.0/Ehr.xsd",
    "RM/Release-1.1.0/Demographic.xsd",
    "RM/Release-1.1.0/EhrExtract.xsd",
];

/// The merged emit-xml XSD input: the v1 core, then the v2 supplement.
#[must_use]
pub(crate) fn xml_emit_files(v1_all_dir: &Path, v2_root: &Path) -> Vec<std::path::PathBuf> {
    RM_FILES_V1_SERVED
        .iter()
        .map(|f| v1_all_dir.join(f))
        .chain(RM_FILES_V2_SUPPLEMENT.iter().map(|f| v2_root.join(f)))
        .collect()
}

/// The RM and BASE `latest` documents of the v2 bundle: the sequence order
/// for a member the merged emit-xml input does not declare.
///
/// NOTE: ITS-REST `overview/Resources.md` §"XML Format": canonical XML MUST
/// conform to the published XSDs, which the `latest` documents are.
pub(crate) const RM_FILES_V2_LATEST: &[&str] = &[
    "RM/latest/Common.xsd",
    "RM/latest/DataStructures.xsd",
    "RM/latest/DataTypes.xsd",
    "RM/latest/Demographic.xsd",
    "RM/latest/Ehr.xsd",
    "RM/latest/EhrExtract.xsd",
    "BASE/latest/BaseTypes.xsd",
    "BASE/latest/Resource.xsd",
];

/// Resolve the v2 `latest` RM and BASE file paths under the v2 root.
#[must_use]
pub(crate) fn v2_latest_files(v2_root: &Path) -> Vec<std::path::PathBuf> {
    RM_FILES_V2_LATEST.iter().map(|f| v2_root.join(f)).collect()
}

/// The AM/OPT 1.4 closure (`Template.xsd` and its includes) of the v2 bundle,
/// `Template.xsd` first.
pub(crate) const AM_FILES: &[&str] = &[
    "AM/Release-1.4/Template.xsd",
    "AM/Release-1.4/OpenehrProfile.xsd",
    "AM/Release-1.4/Archetype.xsd",
    "AM/Release-1.4/Resource.xsd",
    "RM/Release-1.1.0/Common.xsd",
    "RM/Release-1.1.0/DataStructures.xsd",
    "RM/Release-1.1.0/DataTypes.xsd",
    "BASE/Release-1.2.0/BaseTypes.xsd",
];

/// Resolve the AM/OPT 1.4 closure under the v2 bundle root.
#[must_use]
pub(crate) fn am_files(v2_root: &Path) -> Vec<std::path::PathBuf> {
    AM_FILES.iter().map(|f| v2_root.join(f)).collect()
}

/// The AM/OPT 1.4 closure of the v1 bundle, whose documents the same model
/// reads.
const AM_FILES_V1: &[&str] = &[
    "Template.xsd",
    "OpenehrProfile.xsd",
    "Archetype.xsd",
    "Resource.xsd",
    "BaseTypes.xsd",
];

/// Resolve the v1 AM/OPT 1.4 closure under the `ALL/` bundle dir.
#[must_use]
pub(crate) fn am_files_v1(all_dir: &Path) -> Vec<std::path::PathBuf> {
    AM_FILES_V1.iter().map(|f| all_dir.join(f)).collect()
}

/// The type names the files under a directory named `dir` declare, for a
/// closure that includes whole RM and BASE documents beside its own.
///
/// # Errors
/// Returns an error if a file cannot be read or parsed as XML.
pub(crate) fn declared_names(
    paths: &[std::path::PathBuf],
    dir: &str,
) -> Result<std::collections::BTreeSet<String>, String> {
    let mut out = std::collections::BTreeSet::new();
    for path in paths
        .iter()
        .filter(|p| p.components().any(|c| c.as_os_str() == dir))
    {
        let text =
            std::fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
        let doc = roxmltree::Document::parse(&text)
            .map_err(|e| format!("parse {}: {e}", path.display()))?;
        out.extend(
            doc.root_element()
                .children()
                .filter(|n| matches!(local(n), "complexType" | "simpleType"))
                .filter_map(|n| n.attribute("name").map(str::to_owned)),
        );
    }
    Ok(out)
}

/// The AOM2 persistent-form closure (`P_Archetype.xsd` and its includes), the
/// form the bundle's `examples/*.xml` use.
///
/// NOTE: `Archetype.xsd` declares `archetype` with a different root type, so it
/// is a separate closure ([`AOM2_MODEL_FILES`]).
pub(crate) const AOM2_FILES: &[&str] = &[
    "P_Archetype.xsd",
    "ArchetypeCommon.xsd",
    "Rules.xsd",
    "Resource.xsd",
    "BaseTypes.xsd",
];

/// Resolve the AOM2 schema file paths under the bundle's `AOM2/` dir.
#[must_use]
pub(crate) fn aom2_files(aom2_dir: &Path) -> Vec<std::path::PathBuf> {
    AOM2_FILES.iter().map(|f| aom2_dir.join(f)).collect()
}

/// The AOM2 model-form closure (`Archetype.xsd` and its includes).
///
/// Its declared root `ARCHETYPE` is abstract and nothing derives from it, so
/// the entry points are typed to `AUTHORED_ARCHETYPE`.
pub(crate) const AOM2_MODEL_FILES: &[&str] = &[
    "Archetype.xsd",
    "ArchetypeCommon.xsd",
    "Rules.xsd",
    "Resource.xsd",
    "BaseTypes.xsd",
];

/// Resolve the AOM2 model-form schema file paths under the bundle's `AOM2/` dir.
#[must_use]
pub(crate) fn aom2_model_files(aom2_dir: &Path) -> Vec<std::path::PathBuf> {
    AOM2_MODEL_FILES.iter().map(|f| aom2_dir.join(f)).collect()
}

// The two ITS-XML lineages differ only in target namespace.
