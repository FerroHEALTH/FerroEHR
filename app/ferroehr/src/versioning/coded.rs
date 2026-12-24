// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The openEHR code a caller states for `change_type` or `lifecycle_state`.
//!
//! Both are a `DV_CODED_TEXT` of the openEHR terminology (RM common
//! `AUDIT_DETAILS.Change_type_valid`, `VERSION.Lifecycle_state_valid`), and a
//! version keeps the code alone. So a statement the code does not hold is
//! refused: another terminology, a rubric in the place of the code, or a mapping
//! to other codes.
//!
//! NOTE: RM `data_types` `DV_CODED_TEXT` makes `value` "the rubric … from a
//! terminology service", so a version is served with the rubric openEHR gives its
//! code. A stated rubric that differs is accepted, since the published CNF data
//! holds `249` with the rubric "modification" among its valid contributions.

use openehr_rm::prelude::DvCodedText;
use openehr_term::bundle::openehr;

use crate::error::{ServiceError, Violation};
use crate::versioning::audit::OPENEHR;

/// A coded attribute of a version or its audit.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Coded {
    /// The openEHR terminology group its code is of.
    pub(crate) group: &'static str,
    /// The attribute, as a refusal names it.
    pub(crate) path: &'static str,
    /// The RM invariant that holds it to its group.
    pub(crate) invariant: &'static str,
}

/// `AUDIT_DETAILS.change_type`.
pub(crate) const CHANGE_TYPE: Coded = Coded {
    group: "audit_change_type",
    path: "change_type",
    invariant: "AUDIT_DETAILS.Change_type_valid",
};

/// `ORIGINAL_VERSION.lifecycle_state`.
pub(crate) const LIFECYCLE_STATE: Coded = Coded {
    group: "version_lifecycle_state",
    path: "lifecycle_state",
    invariant: "ORIGINAL_VERSION.Lifecycle_state_valid",
};

impl Coded {
    /// The code `stated` states.
    ///
    /// # Errors
    /// [`ServiceError::Unprocessable`] for a code of another terminology, one that
    /// carries mappings, and the refusal of [`Self::member`].
    pub(crate) fn code(self, stated: &DvCodedText) -> Result<&str, ServiceError> {
        let terminology = stated.defining_code.terminology_id.name();
        if terminology != OPENEHR {
            return Err(self.refusal(format!(
                "is coded from {terminology:?}, and only the {OPENEHR} terminology codes it"
            )));
        }
        // NOTE: no openEHR spec keeps a mapping of these two codes anywhere: our own design
        // refuses one, since the version would be served without it.
        if stated.mappings.is_some() {
            return Err(self.refusal("carries mappings, which a version does not keep".to_owned()));
        }
        self.member(&stated.defining_code.code_string)
    }

    /// `code`, once it is a code of the group.
    ///
    /// # Errors
    /// [`ServiceError::Unprocessable`] for anything else, a rubric of the group
    /// included.
    pub(crate) fn member(self, code: &str) -> Result<&str, ServiceError> {
        if openehr().is_valid_code(self.group, code) {
            return Ok(code);
        }
        Err(self.refusal(format!(
            "{code:?} is not a code in the openEHR {} group",
            self.group
        )))
    }

    /// The refusal of a statement that does what `why` says.
    fn refusal(self, why: String) -> ServiceError {
        ServiceError::content_invalid(
            Violation::new(why)
                .with_path(self.path)
                .with_invariant(self.invariant),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openehr_base::containers::NonEmptyVec;
    use openehr_rm::prelude::TermMapping;

    use crate::versioning::audit::openehr_coded_text;

    fn refused(coded: Coded, stated: &DvCodedText) -> bool {
        matches!(
            coded.code(stated),
            Err(ServiceError::Unprocessable { violation, .. })
                if violation.invariant() == Some(coded.invariant)
        )
    }

    #[test]
    fn a_code_of_the_group_is_read_whatever_its_rubric() {
        for rubric in ["creation", "criação", "modification"] {
            let stated = openehr_coded_text("249", rubric.to_owned());
            assert_eq!(CHANGE_TYPE.code(&stated).expect("a code"), "249");
        }
        let draft = openehr_coded_text("553", "incomplete".to_owned());
        assert_eq!(LIFECYCLE_STATE.code(&draft).expect("a code"), "553");
    }

    #[test]
    fn a_code_of_another_terminology_is_refused() {
        let mut stated = openehr_coded_text("249", "creation".to_owned());
        "SNOMED-CT".clone_into(&mut stated.defining_code.terminology_id.value);
        assert!(refused(CHANGE_TYPE, &stated));
        "local".clone_into(&mut stated.defining_code.terminology_id.value);
        assert!(refused(LIFECYCLE_STATE, &stated));
    }

    #[test]
    fn a_rubric_or_a_code_of_another_group_is_refused() {
        for (coded, code) in [
            (CHANGE_TYPE, "creation"),
            (CHANGE_TYPE, "532"),
            (CHANGE_TYPE, ""),
            (LIFECYCLE_STATE, "complete"),
            (LIFECYCLE_STATE, "249"),
        ] {
            let stated = openehr_coded_text(code, String::from("a rubric"));
            assert!(refused(coded, &stated), "{} {code:?}", coded.path);
        }
    }

    #[test]
    fn a_mapped_code_is_refused() {
        let mut stated = openehr_coded_text("249", "creation".to_owned());
        stated.mappings = Some(NonEmptyVec::of(TermMapping {
            r#match: '=',
            purpose: None,
            target: stated.defining_code.clone(),
        }));
        assert!(refused(CHANGE_TYPE, &stated));
    }
}
