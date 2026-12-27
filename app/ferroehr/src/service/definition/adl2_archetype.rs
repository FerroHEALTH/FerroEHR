// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One ADL2 archetype by its `ARCHETYPE_HRID`: the archetype-addressed upload
//! and read, the twins of the ADL 1.4 archetype pair.
//!
//! No openEHR specification governs these operations: the released Definition
//! API puts no archetype on the wire, so they are the CDR's own extension. The
//! artefact kinds are AOM2's (`AOM2/master07` §Artefact Types): the upload takes
//! an `AUTHORED_ARCHETYPE` only, and a template, template overlay or
//! operational template goes to the template upload.

use openehr_adl::meta::summarize;

use crate::error::refusal::Missing;
use crate::error::{ServiceError, Violation};
use crate::service::FerroEhrService;
use crate::storage::adl2_repo::{self, ARCHETYPE_KIND};

use super::types::Adl2Stored;

impl FerroEhrService {
    /// Validate one uploaded ADL2 archetype source and store it, returning its
    /// `ARCHETYPE_HRID` and the term bindings nobody could verify
    /// (`POST /definition/archetype/adl2`).
    ///
    /// The validation and the store are the template upload's
    /// ([`template_adl2_upload`](Self::template_adl2_upload)); before them, the
    /// artefact's concrete type must be `AUTHORED_ARCHETYPE`.
    ///
    /// # Errors
    ///
    /// - Unparseable source (S-codes) → `BadRequest` (`400`).
    /// - A template, template overlay or operational template → `Unprocessable`
    ///   (`422`), naming the kind it is.
    /// - AOM2-invalid source (V-codes) → `ValidationFailed` (`422` on this
    ///   route, which keeps no template-upload remap).
    /// - An artefact with the same HRID already stored → `Conflict` (`409`).
    /// - A database failure (`500`).
    pub async fn archetype_adl2_upload(&self, source: &str) -> Result<Adl2Stored, ServiceError> {
        let archetype = Self::adl2_parse(source).await?;
        authored_archetype_only(summarize(&archetype).kind)?;
        self.adl2_validate_and_store(&archetype, source).await
    }

    /// The ADL2 source of the archetype `an_id`, matched case-insensitively
    /// (BASE `master05` §Composite Identifiers and Case).
    ///
    /// # Errors
    ///
    /// - No archetype with that HRID, a template's HRID included →
    ///   [`Missing::Artefact`] (`404`).
    /// - A database failure (`500`).
    pub async fn archetype_adl2_get(&self, an_id: &str) -> Result<String, ServiceError> {
        adl2_repo::archetype_adl(&self.pool, an_id)
            .await?
            .ok_or_else(|| {
                ServiceError::not_found(Missing::Artefact, format!("ADL2 archetype {an_id}"))
            })
    }
}

/// Refuse every AOM2 artefact kind but the authored archetype.
fn authored_archetype_only(kind: &str) -> Result<(), ServiceError> {
    if kind == ARCHETYPE_KIND {
        return Ok(());
    }
    Err(ServiceError::content_invalid(Violation::new(format!(
        "the source is an ADL2 {kind}, and this route stores archetypes only; \
         upload a template through /definition/template/adl2"
    ))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_authored_archetype_passes_the_kind_check() {
        assert!(authored_archetype_only("archetype").is_ok());
    }

    #[test]
    fn every_template_kind_is_refused_as_unprocessable() {
        for kind in ["template", "template_overlay", "operational_template"] {
            let refusal = authored_archetype_only(kind).expect_err(kind);
            let ServiceError::Unprocessable { violation, .. } = refusal else {
                panic!("{kind}: {refusal:?}");
            };
            assert!(violation.to_string().contains(kind), "{kind}: {violation}");
        }
    }
}
