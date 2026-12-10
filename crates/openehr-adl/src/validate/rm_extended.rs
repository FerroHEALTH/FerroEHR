// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The openEHR RM extended by the class tables of packages that are no RM
//! release, and the class-table reads it shares with [`ProductionRmModel`].

use openehr_rm::v1_2::model;

use super::rm::{
    ProductionRmModel, RmAttr, RmEnum, RmModel, base_type_name, cardinality_bounds,
    production_class, render_declared_type, rm_enum_of,
};
use crate::aom::interval::Bounds;

/// The openEHR RM 1.2.0 of [`ProductionRmModel`] extended by the class tables
/// of further packages.
///
/// An extension class or enumeration is found before an RM one of the same
/// name; an extension class may inherit from RM classes and may be the type
/// of an RM attribute it conforms to, which is the RM adaptation an archetype
/// over such a package needs
/// (`docs/specs/openehr/AM/docs/AOM2/master11-rm_adaptation.adoc`).
///
/// A PROC 1.7.0 Task Planning archetype is validated against
/// `ExtendedRmModel::new(name, &[&openehr_proc::v1_7::model::TABLE,
/// &openehr_proc::v1_7::model::LANG_TABLE])`. The PROC BMM includes RM 1.1.0;
/// this model answers for the RM classes it reaches with RM 1.2.0, the release
/// every other archetype is validated against, in which each type the PROC
/// table names resolves (`tests/it/task_planning_rm.rs`). A GDL2 consumer
/// extends the RM with `openehr_cds::v2_0::model::TABLE` the same way.
#[derive(Debug, Clone, Copy)]
pub struct ExtendedRmModel {
    name: &'static str,
    extensions: &'static [&'static model::ClassTable],
}

impl ExtendedRmModel {
    /// The RM extended by `extensions`, reported as `name`.
    #[must_use]
    pub const fn new(
        name: &'static str,
        extensions: &'static [&'static model::ClassTable],
    ) -> Self {
        Self { name, extensions }
    }

    /// The extension class or RM class named `base`, case-insensitively.
    fn class(&self, base: &str) -> Option<&'static model::RmClass> {
        self.extensions
            .iter()
            .flat_map(|table| table.classes)
            .find(|class| class.name.eq_ignore_ascii_case(base))
            .or_else(|| production_class(base))
    }
}

impl RmModel for ExtendedRmModel {
    fn name(&self) -> &str {
        self.name
    }

    fn type_exists(&self, rm_type: &str) -> bool {
        self.class(base_type_name(rm_type)).is_some()
    }

    fn conforms(&self, sub: &str, sup: &str) -> Option<bool> {
        let child = self.class(base_type_name(sub))?;
        let ancestor = self.class(base_type_name(sup))?;
        Some(class_conforms(child, ancestor))
    }

    fn attribute(&self, rm_type: &str, attr: &str) -> Option<RmAttr> {
        class_attribute(self.class(base_type_name(rm_type))?, attr)
    }

    fn enumeration(&self, rm_type: &str) -> Option<RmEnum> {
        let base = base_type_name(rm_type);
        self.extensions
            .iter()
            .flat_map(|table| table.enumerations)
            .find(|e| e.name.eq_ignore_ascii_case(base))
            .map(rm_enum_of)
            .or_else(|| ProductionRmModel.enumeration(rm_type))
    }
}

/// Whether `child` is `ancestor` or one of its descendants, by the transitive
/// ancestors the table records.
pub(super) fn class_conforms(child: &model::RmClass, ancestor: &model::RmClass) -> bool {
    child.name == ancestor.name || child.ancestors.contains(&ancestor.name)
}

/// Attribute `attr` of `class`, stored or computed, as an [`RmAttr`].
pub(super) fn class_attribute(class: &model::RmClass, attr: &str) -> Option<RmAttr> {
    let a = class
        .attributes
        .iter()
        .chain(class.computed_attributes)
        .find(|a| a.name == attr)?;
    let is_multiple = a.container != model::Container::None;
    Some(RmAttr {
        declared_type: render_declared_type(a.declared_type, a.type_params),
        is_multiple,
        existence: Bounds::new(i32::from(a.is_mandatory), Some(1)),
        // Real BMM cardinality where recorded; the permissive `{0..*}` only for
        // a container the BMM leaves un-cardinalitied (`master04.5` VCACA).
        cardinality: is_multiple.then(|| {
            a.cardinality
                .map_or(Bounds::new(0, None), cardinality_bounds)
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    static DRAFT: [model::RmClass; 1] = [model::RmClass {
        name: "DRAFT_ROOT",
        package: "org.example.draft",
        generated_type: true,
        is_abstract: false,
        ancestors: &["Any", "LOCATABLE", "PATHABLE"],
        descendants: &["DRAFT_ROOT"],
        attributes: &[model::RmAttribute {
            name: "parts",
            declared_type: "DV_TEXT",
            formal: None,
            container: model::Container::List,
            is_mandatory: false,
            type_params: &[],
            cardinality: Some(model::Cardinality {
                lower: 0,
                upper: None,
            }),
            nonempty: true,
            ref_target: None,
        }],
        computed_attributes: &[],
        is_structure_root: false,
        generic_params: &[],
        generic_ancestors: &[],
    }];
    static DRAFT_ENUMERATIONS: [model::RmEnumeration; 1] = [model::RmEnumeration {
        name: "DRAFT_KIND",
        underlying_type: "STRING",
        literals: &[model::RmEnumLiteral {
            name: "one",
            value: model::EnumValue::Str("one"),
        }],
    }];
    static TABLE: model::ClassTable = model::ClassTable {
        classes: &DRAFT,
        enumerations: &DRAFT_ENUMERATIONS,
    };
    static TABLES: [&model::ClassTable; 1] = [&TABLE];

    #[test]
    fn an_extension_class_is_known_and_conforms_to_its_rm_ancestors() {
        let rm = ExtendedRmModel::new("RM with a draft", &TABLES);
        assert!(rm.type_exists("DRAFT_ROOT") && rm.type_exists("draft_root"));
        assert!(!ProductionRmModel.type_exists("DRAFT_ROOT"));
        assert_eq!(rm.conforms("DRAFT_ROOT", "LOCATABLE"), Some(true));
        assert_eq!(rm.conforms("DRAFT_ROOT", "COMPOSITION"), Some(false));
        assert_eq!(rm.conforms("OBSERVATION", "LOCATABLE"), Some(true));
        let parts = rm.attribute("DRAFT_ROOT", "parts").expect("an attribute");
        assert!(parts.is_multiple);
        assert_eq!(parts.declared_type, "DV_TEXT");
        assert!(rm.attribute("DRAFT_ROOT", "missing").is_none());
        assert_eq!(
            rm.attribute("OBSERVATION", "data"),
            ProductionRmModel.attribute("OBSERVATION", "data")
        );
    }

    #[test]
    fn an_extension_enumeration_is_found_before_the_rm_ones() {
        let rm = ExtendedRmModel::new("RM with a draft", &TABLES);
        let kind = rm
            .enumeration("DRAFT_KIND")
            .expect("the extension enumeration");
        assert_eq!(kind.str_values, ["one"]);
        assert!(ProductionRmModel.enumeration("DRAFT_KIND").is_none());
        assert_eq!(
            rm.enumeration("PROPORTION_KIND"),
            ProductionRmModel.enumeration("PROPORTION_KIND")
        );
    }
}
