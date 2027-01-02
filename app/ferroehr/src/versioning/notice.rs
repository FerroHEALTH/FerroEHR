// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a commit says of content it accepted and nobody checked.
//!
//! The commit's answer counts the notices and the notices resource of the
//! version lists them. They never stand in the COMPOSITION. No openEHR spec
//! governs either: our own design (#8189).

use openehr_base::validate::InvariantViolation;
use openehr_sdt::flat::validation::ConstraintBindingCheck;
use openehr_sdt::flat::validation::unchecked::UncheckedCode;
use serde::{Deserialize, Serialize};

use crate::ids::VoId;
use crate::versioning::object_version_id::TreeId;

/// One thing a commit accepted without anyone checking it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Notice {
    /// A code nobody could check.
    NotChecked {
        /// Whether the count of the commit's answer holds it.
        counted: bool,
        /// The archetype path of the node that holds the code.
        path: String,
        /// The terminology the code names.
        terminology: String,
        /// The code.
        code: String,
        /// The terminologies the template constrains it to.
        constrained_to: Vec<String>,
        /// Why nobody could check it.
        reason: Unchecked,
    },
    /// An imported version this CDR holds no operational template for, so no
    /// template checked it (#8335).
    TemplateMissing {
        /// Whether the count of the import's answer holds it.
        counted: bool,
        /// The `archetype_details.template_id` the COMPOSITION names.
        template_id: String,
    },
    /// An imported version the validation of a commit refuses. An import
    /// stores what the source committed (RM common master06 §The Copy
    /// Operation), so the version is held and says so (#8335).
    TemplateRefused {
        /// Whether the count of the import's answer holds it.
        counted: bool,
        /// The `archetype_details.template_id` the COMPOSITION names, if any.
        template_id: Option<String>,
        /// What the validation found.
        violations: Vec<Violation>,
    },
    /// An image the version names by the URI of this server's object store, which
    /// does not hold it (RM `DV_MULTIMEDIA.uri`, #8712).
    ImageMissing {
        /// Whether the count of the answer holds it.
        counted: bool,
        /// The URI, as the version writes it.
        uri: String,
    },
    /// A relayed person act of which nobody judged whether its identifier is a
    /// professional's (EHDS Art. 13(4)): its `relay` grant lists no
    /// `professional_identifier_issuer`, or the issuer numbers devices too and the
    /// identifier has no type.
    ProfessionalNotJudged {
        /// Whether the count of the commit's answer holds it.
        counted: bool,
    },
    /// A relayed act that names a patient or a representative, by the type of
    /// their identifier, where the professional stands.
    PersonNamedAsProfessional {
        /// Whether the count of the commit's answer holds it.
        counted: bool,
    },
}

/// One finding of the validation of an imported version.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Violation {
    /// The path of the node, empty for the COMPOSITION as a whole.
    pub path: String,
    /// What the rule asks.
    pub message: String,
}

impl std::fmt::Debug for Violation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Violation")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl From<InvariantViolation> for Violation {
    fn from(found: InvariantViolation) -> Self {
        Self {
            path: found.path,
            message: found.message,
        }
    }
}

/// Why nobody could check a code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Unchecked {
    /// Its terminology has another name than the constraint gives, and both
    /// may mean one terminology (BASE `master05-identification_package.adoc`
    /// §Equivalence).
    OtherTerminologyName,
    /// Its value set is a terminology server's, which an import does not ask:
    /// the import would hold its transaction open while the server answers.
    ServerNotAsked,
    /// Its value set is a terminology server's, and none is configured.
    NoTerminologyServer,
    /// The terminology server did not answer, or answered with a fault.
    Unreachable,
    /// The terminology server does not know the value set or the code's
    /// terminology; the answer does not say which.
    UnknownToServer,
    /// Its value set is a terminology server's, and the entry that holds it is the one
    /// the template names or fills the open slot beside it (AOM 1.4
    /// `c_attribute.adoc`); nothing says which.
    MayFillSlot,
}

impl Unchecked {
    /// The reason as one token, as the notices write it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OtherTerminologyName => "other-terminology-name",
            Self::ServerNotAsked => "server-not-asked",
            Self::NoTerminologyServer => "no-terminology-server",
            Self::Unreachable => "unreachable",
            Self::UnknownToServer => "unknown-to-server",
            Self::MayFillSlot => "may-fill-slot",
        }
    }
}

impl std::fmt::Debug for Notice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotChecked { path, reason, .. } => f
                .debug_struct("NotChecked")
                .field("path", path)
                .field("reason", reason)
                .finish_non_exhaustive(),
            Self::TemplateMissing { template_id, .. } => f
                .debug_struct("TemplateMissing")
                .field("template_id", template_id)
                .finish_non_exhaustive(),
            Self::TemplateRefused {
                template_id,
                violations,
                ..
            } => f
                .debug_struct("TemplateRefused")
                .field("template_id", template_id)
                .field("violations", violations)
                .finish_non_exhaustive(),
            Self::ImageMissing { uri, .. } => f
                .debug_struct("ImageMissing")
                .field("uri", uri)
                .finish_non_exhaustive(),
            Self::ProfessionalNotJudged { counted } => f
                .debug_struct("ProfessionalNotJudged")
                .field("counted", counted)
                .finish(),
            Self::PersonNamedAsProfessional { counted } => f
                .debug_struct("PersonNamedAsProfessional")
                .field("counted", counted)
                .finish(),
        }
    }
}

impl From<UncheckedCode> for Notice {
    fn from(unchecked: UncheckedCode) -> Self {
        Self::NotChecked {
            counted: true,
            path: unchecked.path,
            terminology: unchecked.terminology,
            code: unchecked.code,
            constrained_to: unchecked.named,
            reason: Unchecked::OtherTerminologyName,
        }
    }
}

impl Notice {
    /// The code of `bound`, whose value set nobody could ask, for `reason`.
    pub(crate) fn unasked(bound: ConstraintBindingCheck, reason: Unchecked) -> Self {
        Self::NotChecked {
            counted: true,
            path: bound.path,
            terminology: bound.instance_terminology,
            code: bound.instance_code,
            constrained_to: vec![bound.query_uri],
            reason,
        }
    }
}

/// The notices of one version an import stores, by the identity the version
/// came with.
#[derive(Debug)]
pub(crate) struct NoticedVersion {
    /// The versioned object.
    pub(crate) vo_id: VoId,
    /// The system that created the version.
    pub(crate) creating_system_id: String,
    /// Its place in the version tree.
    pub(crate) tree: TreeId,
    /// What nobody checked in it.
    pub(crate) notices: Vec<Notice>,
}

/// What the answer of a commit counts over the notices of a version it wrote.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CommitNotices {
    /// The codes nobody could check.
    pub not_checked: usize,
    /// The images the object store does not hold.
    pub image_missing: usize,
    /// The relayed acts whose professional nobody judged.
    pub professional_not_judged: usize,
    /// The relayed acts that name a patient or a representative as the
    /// professional.
    pub person_named_as_professional: usize,
}

impl CommitNotices {
    /// The count over `notices`.
    #[must_use]
    pub fn of(notices: &[Notice]) -> Self {
        let mut count = Self::default();
        for notice in notices {
            match notice {
                Notice::NotChecked { counted: true, .. } => count.not_checked += 1,
                Notice::ImageMissing { counted: true, .. } => count.image_missing += 1,
                Notice::ProfessionalNotJudged { counted: true } => {
                    count.professional_not_judged += 1;
                }
                Notice::PersonNamedAsProfessional { counted: true } => {
                    count.person_named_as_professional += 1;
                }
                Notice::NotChecked { .. }
                | Notice::ProfessionalNotJudged { .. }
                | Notice::PersonNamedAsProfessional { .. }
                | Notice::ImageMissing { .. }
                | Notice::TemplateMissing { .. }
                | Notice::TemplateRefused { .. } => {}
            }
        }
        count
    }

    /// Each kind with its count, as the answer names it.
    #[must_use]
    pub const fn counts(self) -> [(&'static str, usize); 4] {
        [
            ("not-checked", self.not_checked),
            ("image-missing", self.image_missing),
            ("professional-not-judged", self.professional_not_judged),
            (
                "person-named-as-professional",
                self.person_named_as_professional,
            ),
        ]
    }
}

/// What the answer of an import counts over the versions it stored.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportNotices {
    /// The versions whose operational template this CDR does not hold.
    pub template_missing: usize,
    /// The versions the validation of a commit refuses.
    pub template_refused: usize,
    /// The codes nobody could check.
    pub not_checked: usize,
    /// The images the object store does not hold.
    pub image_missing: usize,
    /// The references the caller may read that a `FOLDER` lost to the import
    /// (#8603).
    pub references_dropped: usize,
    /// The `FOLDER`s that got a new latest version where this server judges what a
    /// caller may read: whether another reference went is not told.
    pub references_not_judged: usize,
    /// The version before the import of each `FOLDER` of `references_dropped`.
    pub former_folders: Vec<String>,
    /// The holds of a professional the extract told of that are stored and withhold nothing,
    /// because the access-delay register is off (#8837).
    pub holds_not_in_force: usize,
    /// Since when nobody knows which of two patients the EHR is of, for a caller who is
    /// told it (#8847).
    pub in_doubt_since: Option<jiff::Timestamp>,
}

impl ImportNotices {
    /// The count over `versions`.
    pub(crate) fn of(versions: &[NoticedVersion]) -> Self {
        let mut count = Self::default();
        for version in versions {
            let counted = CommitNotices::of(&version.notices);
            count.not_checked += counted.not_checked;
            count.image_missing += counted.image_missing;
            for notice in &version.notices {
                match notice {
                    Notice::TemplateMissing { .. } => count.template_missing += 1,
                    Notice::TemplateRefused { .. } => count.template_refused += 1,
                    Notice::NotChecked { .. }
                    | Notice::ImageMissing { .. }
                    | Notice::ProfessionalNotJudged { .. }
                    | Notice::PersonNamedAsProfessional { .. } => {}
                }
            }
        }
        count
    }
}
