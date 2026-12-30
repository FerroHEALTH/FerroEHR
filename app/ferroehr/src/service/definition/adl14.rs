// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The ADL 1.4 source archetypes keyed by `ARCHETYPE_ID`, and the conversion of
//! a stored archetype or operational template to ADL 2. The operational
//! templates themselves are `opt14`.
//!
//! ADL 1.4 archetype validity is the `openehr-adl` engine judged as 1.4: an
//! upload parses via [`openehr_adl::assemble::parse_artefact`] in
//! [`openehr_adl::parse::Dialect::Adl14`] (the 1.4-shaped `openehr_am::v2_4`
//! model) and validates against the subset of the phase-1 catalogue
//! corresponding to the ADL 1.4 / AOM 1.4 standalone validity rules, plus VUNT,
//! the one 1.4 rule stated "according to the reference model"
//! ([`openehr_adl::validate::validate_adl14_source`]; ADL1.4 `master08` §Validity
//! Rules, `master05-cadl.adoc` §Internal References, AOM1.4 class invariants).
//! A 1.4 source is never validated post-conversion, which would change what is
//! being judged.
//!
//! NOTE: no openEHR spec governs 1.4 to 2 conversion and the vendored ITS-REST
//! OAS declares no conversion operation, so the conversion is our own design.

use std::collections::BTreeMap;
use std::str::FromStr;

use openehr_adl::adl14::convert::{ConvertConfig, ConvertError, convert};
use openehr_adl::adl14::differ::differentiate;
use openehr_adl::adl14::log::ConversionLog;
use openehr_adl::adl14::opt::{ConvertedRoot, OptConversion};
use openehr_adl::adl14::specialised_codes::check_introduced_codes;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::error::SyntaxError;
use openehr_adl::meta::summarize;
use openehr_adl::parse::Dialect;
use openehr_adl::validate::catalogue::Severity;
use openehr_adl::validate::rm::ProductionRmModel;
use openehr_adl::validate::{ValidationIssue, validate_adl14_source};
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use openehr_am::v2_4::aom2::archetype::authored_archetype::AuthoredArchetype;
use openehr_base::prelude::ArchetypeId;
use openehr_base::validate::InvariantViolation;

use crate::error::refusal::{Invalid, Missing};
use crate::error::{ServiceError, Violation};
use crate::service::FerroEhrService;
use crate::service::ehr::scope::{ScopeJudge, refused};
use crate::storage::archetype_repo;

use super::adl2_engine::on_engine_stack;

// ── the native ADL 1.4 definition calls ─────────────────────────────────────

impl FerroEhrService {
    /// `upload_archetype` — validate a 1.4 archetype
    /// through the `openehr-adl` engine (judged as 1.4) and store it, replacing
    /// any existing one with the same id; only a valid archetype is stored.
    ///
    /// Identity is case-insensitive but storage case-preserving (BASE master05
    /// §Composite Identifiers and Case): the write removes any case-variant of
    /// the id in the same transaction, then inserts the source verbatim — so a
    /// re-upload with different case *replaces* rather than duplicates.
    ///
    /// Returns the stored `ARCHETYPE_ID`, the identity read out of the submitted
    /// source.
    ///
    /// NOTE: no openEHR spec governs what a transport does with the stored identity —
    /// our own design/extension, so a caller can address the artefact without
    /// re-parsing what it sent.
    ///
    /// # Errors
    ///
    /// - Source that fails to parse (S-codes) or fails the ADL 1.4 phase-1
    ///   catalogue (V-codes) → `invalid_archetype` (`422`), the offending
    ///   rule-code mnemonics carried as the validation detail.
    /// - An archetype of that id is stored and `scope` covers no update of it →
    ///   [`ServiceError::ScopeRefused`] (`403`).
    /// - A database failure (`exception` → `500`).
    pub async fn upload_archetype(
        &self,
        adl: String,
        scope: &dyn ScopeJudge,
    ) -> Result<String, ServiceError> {
        // NOTE: no specification names this status token: our own design for a
        // semantically invalid archetype.
        let source = adl.clone();
        on_engine_stack(move || archetype_validate(&source))
            .await?
            .map_err(invalid_archetype)?;
        let id = extract_archetype_id(&adl).ok_or_else(|| ServiceError::Unprocessable {
            kind: Invalid::Archetype,
            violation: Violation::new(
                "ADL 1.4 source is not a valid archetype (missing `archetype` \
                     header or a well-formed ARCHETYPE_ID)",
            ),
        })?;
        let mut conn = self.recorded_conn(&self.pool).await?;
        let mut tx = conn.begin().await?;
        // NOTE: our own design, SMART on openEHR master08 §Resource Scopes gives an update its own
        // permission. An error here drops the transaction, so the stored archetype stays.
        if archetype_repo::replace_archetype(&mut tx, &id.value, &adl).await?
            && !scope.covers_archetype_update()
        {
            return Err(refused());
        }
        self.commit_definition(tx).await?;
        Ok(id.value)
    }

    /// Converts a stored ADL 1.4 archetype (by `ARCHETYPE_ID`) to at-coded
    /// ADL 2.4: the ADL 2 source, the conversion log and the conversion
    /// details, as the one root of an [`OptConversion`] with no fill structure.
    ///
    /// The conversion keeps every 1.4 code, so a composition recorded against
    /// the 1.4 archetype validates against a template over it
    /// (`ADL2/master01-preface.adoc` §Backward Compatibility). A specialised
    /// source, authored flat in ADL 1.4, is checked against its stored parent's
    /// terminology and reduced to its differential form against the parent's
    /// conversion (`ADL2/master09.02` §Differential and Flat Forms). Identity
    /// is case-insensitive (BASE master05 §Composite Identifiers and Case).
    ///
    /// NOTE: no openEHR spec governs 1.4 to 2 conversion: our own design, served
    /// as the extension route `GET /definition/archetype/adl1.4/{archetype_id}/adl2`.
    ///
    /// # Errors
    ///
    /// - No archetype with that id → `artefact_does_not_exist` (`404`).
    /// - The stored source does not convert (parse / unsupported kind), a
    ///   specialised source's parent is not stored or introduces a term code
    ///   without the dots its depth requires, or the conversion result carries
    ///   a node with no ADL2 syntax → `content_invalid` (`422`).
    /// - A database failure (`exception` → `500`).
    pub async fn adl14_convert_to_adl2(
        &self,
        an_id: String,
    ) -> Result<OptConversion, ServiceError> {
        let source = self.get_archetype(&an_id).await?;
        let archetype = on_engine_stack(move || parse_artefact(&source, Dialect::Adl14))
            .await?
            .map_err(|errs| conversion_refused(ConvertError::Parse(errs)))?;
        let parent = self.stored_parent(&archetype).await?;
        Box::pin(on_engine_stack(move || {
            converted(an_id, &archetype, parent)
        }))
        .await?
    }

    /// The stored 1.4 parent of a specialised archetype, `None` for a
    /// top-level one, once the child's new term codes carry the specialisation
    /// dots its depth requires ([`check_introduced_codes`], AOM 1.4
    /// `master07-ontology_package.adoc` §Specialisation Depth).
    ///
    /// # Errors
    ///
    /// - The parent is not stored or does not parse, or the check refuses the
    ///   child → `content_invalid` (`422`).
    /// - A database failure (`500`).
    async fn stored_parent(
        &self,
        archetype: &Archetype,
    ) -> Result<Option<Archetype>, ServiceError> {
        let Some(parent_id) = summarize(archetype).parent_archetype_id else {
            return Ok(None);
        };
        let parent_source = archetype_repo::archetype_adl(&self.pool, &parent_id)
            .await?
            .ok_or_else(|| {
                ServiceError::content_invalid(Violation::new(format!(
                    "1.4 → 2 conversion failed: the parent archetype {parent_id} is not \
                     stored, so the specialised archetype's differential form cannot be derived"
                )))
            })?;
        let parent = on_engine_stack(move || parse_artefact(&parent_source, Dialect::Adl14))
            .await?
            .map_err(|errs| conversion_refused(ConvertError::Parse(errs)))?;
        check_introduced_codes(archetype, &parent).map_err(conversion_refused)?;
        Ok(Some(parent))
    }
}

/// The ADL 2 form of `archetype`, stored as `an_id`: differential against `parent` where
/// it specialises one.
///
/// # Errors
/// [`conversion_refused`], or `content_invalid` (`422`) for a result with no ADL 2 syntax.
fn converted(
    an_id: String,
    archetype: &Archetype,
    parent: Option<Archetype>,
) -> Result<OptConversion, ServiceError> {
    let mut log = ConversionLog::default();
    let mut converted =
        convert(archetype, &ConvertConfig::default(), &mut log).map_err(conversion_refused)?;
    if let Some(parent) = parent {
        let flat_parent = convert(
            &parent,
            &ConvertConfig::default(),
            &mut ConversionLog::default(),
        )
        .map_err(conversion_refused)?;
        differentiate(&mut converted, &flat_parent);
    }
    let adl2 = openehr_adl::print::print(&converted).map_err(|e| {
        ServiceError::content_invalid(
            Violation::new(format!("1.4 → 2 conversion produced unprintable ADL2: {e}"))
                .with_source(e),
        )
    })?;
    let conversion_details = if let Archetype::AuthoredArchetype(authored) = &converted
        && let AuthoredArchetype::AuthoredArchetype(data) = authored.as_ref()
    {
        data.description
            .as_ref()
            .and_then(|d| d.conversion_details.clone())
            .unwrap_or_default()
    } else {
        BTreeMap::new()
    };
    Ok(OptConversion {
        roots: vec![ConvertedRoot {
            archetype_id: an_id,
            adl2,
            log,
            conversion_details,
        }],
        structure: Vec::new(),
    })
}

// ── the archetype store ──────────────────────────────────────────────────────

impl FerroEhrService {
    /// The ADL 1.4 source of the archetype with id `an_id` (interchange form).
    /// Identity is case-insensitive.
    ///
    /// # Errors
    ///
    /// - No archetype with that id → [`Missing::Artefact`] (`404`).
    /// - A database failure (`500`).
    pub async fn get_archetype(&self, an_id: &str) -> Result<String, ServiceError> {
        archetype_repo::archetype_adl(&self.pool, an_id)
            .await?
            .ok_or_else(|| ServiceError::not_found(Missing::Artefact, format!("archetype {an_id}")))
    }

    /// Delete an archetype by id (case-insensitive).
    ///
    /// # Errors
    ///
    /// - No archetype with that id → [`Missing::Artefact`] (`404`).
    /// - A database failure (`500`).
    pub async fn delete_archetype(&self, an_id: &str) -> Result<(), ServiceError> {
        let mut conn = self.recorded_conn(&self.pool).await?;
        let mut tx = conn.begin().await?;
        if archetype_repo::delete_archetype(&mut tx, an_id).await? {
            self.commit_definition(tx).await
        } else {
            Err(ServiceError::not_found(
                Missing::Artefact,
                format!("archetype {an_id}"),
            ))
        }
    }
}

// ── stateless validity helpers ────────────────────────────────────────────────

/// Validate an ADL 1.4 source through the `openehr-adl` engine, judged **as
/// 1.4** (`openehr_adl::validate::validate_adl14_source`). An unparseable
/// source (S-codes) or a catalogue failure (V-codes) is a
/// [`ServiceError::ValidationFailed`] carrying the rule-code mnemonics —
/// `upload_archetype` maps it to `invalid_archetype` / `content_invalid`
/// (`422`; ADL1.4 `master08` §Validity Rules).
///
/// The reference model is the generated openEHR RM 1.2.0
/// ([`ProductionRmModel`]), so the one ADL 1.4 validity rule that is stated
/// "according to the reference model" — VUNT, `use_node` type conformance
/// (`ADL1.4/master05-cadl.adoc` §Internal References L512-513) — is reached by
/// an upload instead of being unreachable behind a phase-1-only entry point.
fn archetype_validate(adl: &str) -> Result<(), ServiceError> {
    let issues =
        validate_adl14_source(adl, &ProductionRmModel).map_err(archetype_syntax_failure)?;
    let errors: Vec<InvariantViolation> = issues
        .iter()
        .filter(|i| i.severity == Severity::Error)
        .map(issue_to_validation_error)
        .collect();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(ServiceError::ValidationFailed(errors))
    }
}

/// Report a refused archetype as [`Invalid::Archetype`] (`422`), its
/// violations joined into one detail; every other refusal passes through.
fn invalid_archetype(e: ServiceError) -> ServiceError {
    match e.flattened() {
        ServiceError::Unprocessable {
            kind: Invalid::Content,
            violation,
        } => ServiceError::Unprocessable {
            kind: Invalid::Archetype,
            violation,
        },
        other => other,
    }
}

/// Maps an ADL 1.4 archetype parse failure to a
/// [`ServiceError::ValidationFailed`] carrying the S-code mnemonics.
///
/// ITS-REST 1.1.0 surfaces no archetype route, so no released wire status
/// attaches: the `invalid_archetype` status is our own.
fn archetype_syntax_failure(errs: Vec<SyntaxError>) -> ServiceError {
    ServiceError::ValidationFailed(
        errs.into_iter()
            .map(|e| {
                InvariantViolation::at(
                    e.code.mnemonic(),
                    format!("{} (line {}, column {})", e.message, e.line, e.column),
                )
            })
            .collect(),
    )
}

/// Render one [`ValidationIssue`] as an [`InvariantViolation`]: the rule-code
/// mnemonic is the machine-readable key, the human detail (plus the archetype
/// path where derivable) is the message.
fn issue_to_validation_error(i: &ValidationIssue) -> InvariantViolation {
    InvariantViolation::at(
        i.code.mnemonic(),
        match &i.path {
            Some(p) => format!("{} (at {p})", i.message),
            None => i.message.clone(),
        },
    )
}

/// Extract the `ARCHETYPE_ID` from ADL 1.4 source: the source must begin with
/// the `archetype` keyword line (optionally `archetype (adl_version=…)`) and
/// carry a well-formed `ARCHETYPE_ID` (BASE `master05` §Archetype Identifiers)
/// on the next non-blank line.
fn extract_archetype_id(adl: &str) -> Option<ArchetypeId> {
    // Tolerate a leading UTF-8 BOM (present in the vendored .adl fixtures).
    let adl = adl.trim_start_matches('\u{feff}');
    let mut lines = adl.lines().map(str::trim).filter(|l| !l.is_empty());
    let header = lines.next()?;
    let is_header = header == "archetype"
        || header.starts_with("archetype ")
        || header.starts_with("archetype(");
    if !is_header {
        return None;
    }
    let id_line = lines.next()?;
    ArchetypeId::from_str(id_line).ok()
}

/// The `422` a 1.4 → 2 conversion failure answers.
fn conversion_refused(e: ConvertError) -> ServiceError {
    ServiceError::content_invalid(
        Violation::new(format!("1.4 → 2 conversion failed: {e}")).with_source(e),
    )
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::*;

    /// An archetype near the most levels the parser reads is validated and converted on the
    /// engine's stack. An overflow of the stack would end the process.
    #[tokio::test]
    async fn the_deepest_archetype_stays_on_the_engine_stack() {
        let levels = 500;
        let mut below = "SECTION[at9999] matches {*}".to_owned();
        let mut terms = "[\"at9999\"] = <text = <\"t\"> description = <\"d\">> ".to_owned();
        for level in (0..levels).rev() {
            below = format!("SECTION[at{level:04}] matches {{ items matches {{ {below} }} }}");
            write!(
                terms,
                "[\"at{level:04}\"] = <text = <\"t\"> description = <\"d\">> "
            )
            .expect("a String write");
        }
        let source = format!(
            "archetype (adl_version=1.4)\n\topenEHR-EHR-SECTION.deep.v1\n\n\
             concept\n\t[at0000]\n\n\
             language\n\toriginal_language = <[ISO_639-1::en]>\n\n\
             description\n\toriginal_author = <[\"name\"] = <\"n\">>\n\t\
             details = <[\"en\"] = <language = <[ISO_639-1::en]> purpose = <\"p\">>>\n\t\
             lifecycle_state = <\"AuthorDraft\">\n\n\
             definition\n\t{below}\n\n\
             ontology\n\tterm_definitions = <[\"en\"] = <items = < {terms} >>>\n"
        );
        let archetype = on_engine_stack(move || {
            // Whether it is valid is not the question: the walk ends.
            drop(archetype_validate(&source));
            parse_artefact(&source, Dialect::Adl14)
        })
        .await
        .expect("the engine thread ends")
        .expect("the parser takes that many levels");
        let id = "openEHR-EHR-SECTION.deep.v1".to_owned();
        on_engine_stack(move || drop(converted(id, &archetype, None)))
            .await
            .expect("the engine thread ends");
    }

    #[test]
    fn archetype_id_extraction() {
        let adl = "\u{feff}archetype (adl_version=1.4)\n\
                   \topenEHR-EHR-COMPOSITION.prescription.v1\n\n\
                   concept\n\t[at0000]";
        assert_eq!(
            extract_archetype_id(adl).map(|a| a.value),
            Some("openEHR-EHR-COMPOSITION.prescription.v1".to_owned())
        );
        // No `archetype` header → not valid.
        assert!(extract_archetype_id("concept\n[at0000]").is_none());
        // Header but the id line is not a well-formed ARCHETYPE_ID.
        assert!(extract_archetype_id("archetype\n  not-an-archetype-id").is_none());
    }
}
