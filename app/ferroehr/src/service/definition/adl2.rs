// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The ADL2 definitions: ADL2 artefacts (archetype /
//! template / `operational_template`) keyed by `ARCHETYPE_HRID`, on the
//! `adl2_artefact` store.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): stored template/query artefacts served verbatim + \
              ADL/OPT wire envelopes"
)]

use std::sync::Arc;

use openehr_adl::assemble::parse_artefact;
use openehr_adl::hrid::raw_id_concept;
use openehr_adl::meta::{ArtefactSummary, summarize};
use openehr_adl::opt::RawOpt;
use openehr_adl::parse::Dialect;
use openehr_adl::validate::catalogue::Severity;
use openehr_adl::validate::resource_meta::check_base_description;
use openehr_adl::validate::rm::production_model_governs;
use openehr_adl::validate::{validate_source, validate_source_integrity};
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use openehr_base::validate::InvariantViolation;
use openehr_sdt::flat::example::{DetailLevel, Example, ExampleType};
use openehr_sdt::flat::room::MAX_TEMPLATE_BYTES;
use openehr_sdt::flat::webtemplate::builder_v2_4::build_web_template_v2_4;

use crate::db::acquire::{acquire, awaiting};
use crate::draft_model::RM_WITH_DRAFTS;
use openehr_sdt::flat::webtemplate::model::WebTemplate;
use serde_json::Value;
use sqlx::PgConnection;

use crate::error::refusal::Missing;
use crate::error::{ServiceError, Violation};
use crate::service::FerroEhrService;
use crate::service::list::Page;
use crate::storage::adl2_repo::{self, NewArtefact, is_template_kind};
use crate::storage::template_repo;

use super::adl2_engine::{compiled, join_syntax_errors, not_built, on_engine_stack, within_limits};
use super::adl2_resolution::{parse_stored, repository_of, resolve_stored, wire_reference};
use super::page_bounds;
use super::types::Adl2Stored;
use super::version_selector::check_version_selector;

/// The `WebTemplate`-cache key namespace for ADL2/OPT2 templates. The trailing
/// ASCII Unit Separator (`U+001F`) cannot appear in a grammar-legal
/// archetype/template id (printable ASCII —
/// `docs/specs/openehr/BASE/docs/base_types/master05-identification_package.adoc`
/// §Archetype Identifiers), so an ADL2 entry can never collide with an OPT 1.4
/// entry keyed by the plain identity-canonical form. No openEHR spec governs the
/// cache — our own design/extension.
const ADL2_CACHE_NS: &str = "adl2\u{1f}";

/// Held by the one request that compiles a stored template, over its read of the store: those
/// that wait hold no source and no connection, and find in the cache what it made. It is not
/// the turn of the engine, for an upload waits for that one with a connection in its hand (our
/// own design).
static COMPILING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

// ── domain logic (the ServiceError layer under the catalog) ──────────────────

impl FerroEhrService {
    /// Validates one uploaded ADL2 source with the `openehr-adl` engine and
    /// stores it, returning its `ARCHETYPE_HRID` and the term bindings nobody could
    /// verify (`POST /definition/template/adl2`).
    ///
    /// The read, the validation and the write share one transaction under
    /// `adl2_repo::write_lock`, which the delete takes too. The openEHR RM with
    /// the draft packages ([`RM_WITH_DRAFTS`]) governs openEHR-published
    /// archetypes; a foreign model skips the RM pass (`AOM2/master04.3`
    /// §Reference Model Type Matching). External term bindings are verified
    /// through the terminology resolver (VETDF, `master03` §Validity Rules).
    /// Under a `spec_profile` whose BASE states them, an empty `original_author`
    /// or `lifecycle_state` is invalid too.
    ///
    /// # Errors
    ///
    /// - Unparseable source (S-codes) → `BadRequest` (`400`, `responses/400.yaml`).
    /// - AOM2-invalid source (V-codes) → `ValidationFailed` with the rule codes,
    ///   answered `400` (`operations/definition_template_adl2_upload.yaml`).
    /// - Its operational template copies too much → `Unprocessable`, answered `400`.
    /// - An artefact with the same HRID already stored → `Conflict` (`409`).
    /// - A database failure (`500`).
    pub async fn template_adl2_upload(&self, source: &str) -> Result<Adl2Stored, ServiceError> {
        let archetype = Self::adl2_parse(source).await?;
        self.adl2_validate_and_store(&archetype, source).await
    }

    /// Replaces the source stored under `an_id` by `source`, a text this server
    /// carries, when the stored one is a text it carried before (`former`, SHA-256
    /// digests). `false` leaves the store as it was.
    ///
    /// The digest is compared in the statement that writes, so of two servers that
    /// start together one replaces the text and the other finds it replaced. The
    /// write moves `definition_revision`, so every server drops what it compiled of
    /// the former text.
    ///
    /// # Errors
    ///
    /// A database failure (`500`).
    pub(crate) async fn adl2_replace_former(
        &self,
        an_id: &str,
        source: &str,
        former: &[&str],
    ) -> Result<bool, ServiceError> {
        let mut conn = self.recorded_conn(&self.pool).await?;
        let mut tx = conn.begin().await?;
        adl2_repo::write_lock(&mut tx).await?;
        if !adl2_repo::replace_former(&mut tx, an_id, source, former).await? {
            return Ok(false);
        }
        let revision = template_repo::definition_revision(&mut tx).await?;
        self.commit_definition(tx).await?;
        self.definitions.confirm(revision);
        Ok(true)
    }

    /// Parse one uploaded ADL2 source on the engine stack.
    ///
    /// # Errors
    ///
    /// Unparseable source (S-codes) → `BadRequest` (`400`).
    pub(super) async fn adl2_parse(source: &str) -> Result<Archetype, ServiceError> {
        let owned = source.to_owned();
        on_engine_stack(move || parse_artefact(&owned, Dialect::Adl2))
            .await?
            .map_err(|errs| syntax_bad_request(&errs))
    }

    /// Validate a parsed ADL2 artefact against the store and keep its source,
    /// returning what it stored. The errors are
    /// [`template_adl2_upload`](Self::template_adl2_upload)'s after the parse.
    ///
    /// # Errors
    ///
    /// - AOM2-invalid source (V-codes) → `ValidationFailed` with the rule codes.
    /// - Its operational template copies too much → `Unprocessable`.
    /// - An artefact with the same HRID already stored → `Conflict` (`409`).
    /// - A database failure (`500`).
    pub(super) async fn adl2_validate_and_store(
        &self,
        archetype: &Archetype,
        source: &str,
    ) -> Result<Adl2Stored, ServiceError> {
        let governed = production_model_governs(archetype);
        // VETDF: external term bindings are verified against the terminology
        // service, pre-resolved here into the synchronous validator seam
        // (`master03` §Validity Rules; see [`AdlTerminologyResolver`]).
        let mut resolver = if governed {
            Some(self.adl2_terminology_resolver(archetype).await)
        } else {
            None
        };
        let unverified = resolver
            .as_mut()
            .map_or_default(|resolver| std::mem::take(&mut resolver.unverified));
        let mut conn = self.recorded_conn(&self.pool).await?;
        let mut tx = conn.begin().await?;
        adl2_repo::write_lock(&mut tx).await?;
        let sources = adl2_repo::sources(&mut tx).await?;
        let owned = source.to_owned();
        let parsed = archetype.clone();
        let (issues, limits) = on_engine_stack(move || {
            // The repository is parsed on every call: a memoized one would cost its
            // invalidation on every ADL2 write (our own design).
            let repo = repository_of(sources.iter().filter_map(|source| parse_stored(source)));
            let issues = match resolver {
                Some(resolver) => validate_source(&owned, Some(&repo), &RM_WITH_DRAFTS, &resolver),
                None => validate_source_integrity(&owned, Dialect::Adl2, Some(&repo)),
            };
            (issues, within_limits(&parsed, &repo))
        })
        .await?;
        let mut issues = issues.map_err(|errs| syntax_bad_request(&errs))?;
        issues.extend(check_base_description(archetype, self.spec_profile.base()));

        let errors: Vec<InvariantViolation> = issues
            .iter()
            .filter(|i| i.severity == Severity::Error)
            .map(|i| {
                // The rule-code mnemonic is the machine-readable key; the human
                // detail (and the archetype path where derivable) is the message.
                InvariantViolation::at(
                    i.code.mnemonic(),
                    match &i.path {
                        Some(p) => format!("{} (at {p})", i.message),
                        None => i.message.clone(),
                    },
                )
            })
            .collect();
        if !errors.is_empty() {
            return Err(ServiceError::ValidationFailed(errors));
        }
        limits?;
        let summary = summarize(archetype);
        Self::adl2_persist(&mut tx, &summary, source).await?;
        let revision = template_repo::definition_revision(&mut tx).await?;
        self.commit_definition(tx).await?;
        self.definitions.confirm(revision);
        Ok(Adl2Stored {
            id: summary.archetype_id,
            unverified,
        })
    }

    /// Store a validated ADL2 artefact in `tx`. An artefact already stored under
    /// any case-variant of the same HRID is a `409` (the REST contract declares
    /// `409_template_already_exists.yaml`). The insert is verbatim (BASE
    /// master05 §Composite Identifiers and Case).
    ///
    /// The artefact's declared `specialize` parent travels with it into
    /// `parent_hrid`: it is the archetype-lineage edge AQL resolves a parent
    /// query through (BASE Artefact Identification
    /// `master07-referencing.adoc` §Supporting Archetype-based Querying: for a
    /// specialised archetype the lineage "can only be obtained from the
    /// operational form of the archetype"), and the engine has already
    /// extracted it into the [`ArtefactSummary`] during validation.
    async fn adl2_persist(
        tx: &mut PgConnection,
        summary: &ArtefactSummary,
        source: &str,
    ) -> Result<(), ServiceError> {
        let kind = store_kind(summary.kind);
        let inserted = adl2_repo::insert(
            &mut *tx,
            NewArtefact {
                hrid: &summary.archetype_id,
                kind,
                adl: source,
                parent_hrid: summary.parent_archetype_id.as_deref(),
            },
        )
        .await?;
        if !inserted {
            return Err(ServiceError::conflict(format!(
                "an ADL2 template with id '{}' already exists",
                summary.archetype_id
            )));
        }
        // Maintain the `template_ref` registry (the version.template_id FK
        // target) in the same transaction: a template-kind HRID is a commit
        // addressable wire identity (`clinical/0002_baseline_definitions.sql`
        // §template_ref).
        if is_template_kind(kind) {
            template_repo::register_template_ref(tx, &summary.archetype_id).await?;
        }
        Ok(())
    }

    /// Resolve a wire `template_id` (`+` optional `version`) to the exact stored
    /// `ARCHETYPE_HRID`. A full HRID matches case-insensitively; any other
    /// `template_id` (`…concept.v1`, or `…concept` + a `version`) resolves by
    /// the engine's rule (BASE Artefact Identification
    /// `master07-referencing.adoc` §Referencing): the newest version carrying
    /// the given version parts, a release before its pre-releases, and a
    /// pre-release only by its full version (`template_id_adl2.yaml`: "a
    /// partial `template_id` will resolve to 'latest' major version").
    ///
    /// # Errors
    ///
    /// - A `version` that is no SEMVER version or prefix → `BadRequest`
    ///   (`400`), before any lookup.
    /// - No stored artefact matches → `NotFound` (`404`).
    pub(super) async fn adl2_resolve(
        &self,
        template_id: &str,
        version: Option<&str>,
    ) -> Result<String, ServiceError> {
        version.map(check_version_selector).transpose()?;
        // Fast path: an exact HRID (no explicit version filter).
        if version.is_none()
            && let Some(stored) =
                adl2_repo::find(&mut *acquire(&self.pool).await?, template_id).await?
        {
            return Ok(stored.hrid);
        }
        // Every other read resolves by the engine's rule over the (small)
        // registry.
        let hrids = adl2_repo::hrids(&self.pool).await?;
        resolve_stored(&wire_reference(template_id, version), hrids).ok_or_else(|| {
            ServiceError::not_found(
                Missing::Template,
                format!(
                    "ADL2 template {template_id}{}",
                    version.map_or_default(|v| format!(" at version {v}"))
                ),
            )
        })
    }

    /// Project the stored ADL2 source into its `OperationalTemplateV2` canonical
    /// JSON (`GET …/adl2/{template_id}` with `Accept: application/json`).
    ///
    /// A stored `operational_template` is serialized as-is; any other kind is
    /// compiled to its OPT first.
    ///
    /// # Errors
    ///
    /// - The stored source does not parse → `Internal` (`500`; a stored source
    ///   was engine-valid at upload, so this is a server fault).
    /// - A constituent archetype is not stored → `ValidationFailed` (`422`,
    ///   one `VARXR` violation per missing archetype id).
    /// - The OPT cannot be compiled otherwise → `Unprocessable` (`422`).
    pub(super) async fn adl2_opt_json(&self, source: &str) -> Result<String, ServiceError> {
        let _alone = awaiting(COMPILING.lock()).await;
        self.adl2_compiled(source, |opt| {
            Ok(openehr_its::json::to_canonical_json(&opt.template))
        })
        .await
    }

    /// Generate an example COMPOSITION for a stored ADL2 template
    /// (`GET …/definition/template/adl2/{template_id}/example`).
    ///
    /// The stored source is resolved (`template_id` → HRID), parsed, compiled to
    /// its operational template (`create_opt`), turned into a `WebTemplate` by
    /// the `v2_4` front end
    /// ([`openehr_sdt::flat::webtemplate::builder_v2_4::build_web_template_v2_4`]),
    /// and walked into a canonical example COMPOSITION at the requested
    /// [`DetailLevel`] by the same generator the ADL 1.4 example endpoint uses.
    /// The `output` form ([`ExampleType::Output`]) carries a deterministic `uid`.
    /// Example generation is not spec-mandated; a generated example is validated
    /// by the template-independent RM-invariant and terminology pass
    /// ([`openehr_sdt::rm_instance::validate_rm_and_terminology`]).
    ///
    /// # Errors
    ///
    /// - [`ServiceError::NotFound`] (`404`) — no stored template matches
    ///   `template_id`.
    /// - [`ServiceError::Internal`] (`500`) — the stored source does not parse
    ///   (it was engine-valid at upload, so this is a server fault).
    /// - [`ServiceError::ValidationFailed`] (`422`) — a constituent archetype
    ///   is not stored (one `VARXR` violation per missing archetype id).
    /// - [`ServiceError::Unprocessable`] (`422`) — the OPT cannot be compiled
    ///   otherwise or built into a `WebTemplate`.
    /// - [`ServiceError::BadRequest`] (`400`) — the template's root is neither a
    ///   COMPOSITION nor a party class, or a party template constrains no
    ///   identity, so no example exists for it.
    /// - [`ServiceError::Internal`] (`500`) — the generated document does not
    ///   build.
    pub(super) async fn adl2_example(
        &self,
        template_id: &str,
        level: DetailLevel,
        kind: ExampleType,
    ) -> Result<Example, ServiceError> {
        let wt = self.web_template_adl2(template_id).await?;
        let mut example = super::opt14::example_or_refusal(Arc::clone(&wt), level).await?;
        if kind == ExampleType::Output {
            example
                .apply_output_uid(&wt.template_id)
                .map_err(|e| ServiceError::internal("generate the template example", e))?;
        }
        Ok(example)
    }

    /// The [`WebTemplate`] of the stored ADL2 template `template_id` resolves to, for the
    /// example endpoint: as a commit reads it, with an unknown template answered as a
    /// missing resource.
    ///
    /// # Errors
    ///
    /// - [`ServiceError::NotFound`] (`404`) — no stored template matches.
    /// - Every other error the read of a stored template gives.
    pub async fn web_template_adl2(
        &self,
        template_id: &str,
    ) -> Result<Arc<WebTemplate>, ServiceError> {
        self.adl2_resolve(template_id, None).await?;
        self.web_template_adl2_cached(template_id).await
    }

    /// The cached [`WebTemplate`] of a stored ADL2/OPT2 template for a FLAT or
    /// STRUCTURED commit, the fallback of
    /// [`web_template`](crate::service::FerroEhrService::web_template) for an id
    /// that names no ADL 1.4 template. It carries the AOM2 conformance
    /// constraints ([`build_web_template_v2_4`]).
    ///
    /// NOTE: the cache key is namespaced by [`ADL2_CACHE_NS`], a control character no
    /// legal id contains (BASE `master05-identification_package.adoc`), so the dialects never collide.
    ///
    /// # Errors
    ///
    /// - [`ServiceError::Unprocessable`] (`422`) — no ADL2 template matches (an
    ///   unknown referenced template on a commit is a *semantic* error, matching
    ///   the OPT 1.4 side —
    ///   `docs/specs/openehr/ITS-REST/specifications/responses/422.yaml`) or the
    ///   stored OPT2 cannot be built into a `WebTemplate`.
    /// - [`ServiceError::Internal`] (`500`) — the stored ADL2 source does not
    ///   parse (it was engine-valid at upload, so this is a server fault).
    /// - [`ServiceError::Database`] — a store read failed.
    pub(crate) async fn web_template_adl2_cached(
        &self,
        template_id: &str,
    ) -> Result<Arc<WebTemplate>, ServiceError> {
        let key = format!(
            "{ADL2_CACHE_NS}{}",
            crate::templates::identity::canonical_key(template_id)
        );
        let generation = self.definitions.current();
        if let Some(wt) = generation.web_templates.get(&key).await {
            return Ok(wt);
        }
        let _alone = awaiting(COMPILING.lock()).await;
        // Another request may have built it while this one waited.
        if let Some(wt) = generation.web_templates.get(&key).await {
            return Ok(wt);
        }
        // An unknown template is the commit-path 422 of the OPT 1.4 side (`web_template`).
        let hrid = match self.adl2_resolve(template_id, None).await {
            Err(ServiceError::NotFound(_)) => {
                return Err(ServiceError::content_invalid(Violation::new(format!(
                    "operational template not known: {template_id}"
                ))));
            }
            resolved => resolved?,
        };
        let source = self.adl2_get(&hrid).await?;
        let id = template_id.to_owned();
        let built = self.adl2_compiled(&source, move |opt| {
            build_web_template_v2_4(
                &opt.template,
                &opt.prohibited_attributes,
                MAX_TEMPLATE_BYTES,
            )
            .map(Box::new)
            .map_err(|e| not_built(&id, e))
        });
        let built = Box::pin(built).await?;
        generation
            .web_templates
            .get_or_build(&key, || Ok(*built))
            .await
            .map_err(|e| ServiceError::internal("keep a Web Template", e))
    }

    /// What `make` makes of the operational template that stored ADL2 `source` compiles
    /// to ([`compiled`]). All of it is one turn on the engine stack, so nothing that large
    /// waits for another turn, and the store is read before it. The caller holds
    /// [`COMPILING`].
    ///
    /// # Errors
    ///
    /// - The errors of [`compiled`] and of `make`.
    /// - A database failure (`500`).
    async fn adl2_compiled<T: Send + 'static>(
        &self,
        source: &str,
        make: impl FnOnce(&RawOpt) -> Result<T, ServiceError> + Send + 'static,
    ) -> Result<T, ServiceError> {
        let sources = adl2_repo::sources(&mut *acquire(&self.pool).await?).await?;
        let source = source.to_owned();
        on_engine_stack(move || make(&compiled(&source, &sources)?)).await?
    }

    /// The ADL2 source of the artefact with `ARCHETYPE_HRID` `an_id`; absent
    /// → `artefact_does_not_exist` (`404`).
    pub(super) async fn adl2_get(&self, an_id: &str) -> Result<String, ServiceError> {
        adl2_repo::adl(&self.pool, an_id).await?.ok_or_else(|| {
            ServiceError::not_found(Missing::Artefact, format!("ADL2 artefact {an_id}"))
        })
    }

    /// Delete the ADL2 artefact `an_id` (case-insensitive).
    ///
    /// # Errors
    ///
    /// - No artefact with that HRID → [`Missing::Artefact`] (`404`).
    /// - A template committed versions use, or an artefact another stored one
    ///   depends on → `Conflict` (`409`; no openEHR spec governs the in-use
    ///   refusal, our own integrity design).
    /// - A database failure (`500`).
    pub async fn delete_artefact(&self, an_id: &str) -> Result<(), ServiceError> {
        // Resolve the stored (case-preserved) HRID + kind, count references,
        // and delete in ONE transaction, mirroring `opt_delete`; the
        // `version.template_id` → `template_ref` foreign key (NO ACTION)
        // remains the race-free backstop under a concurrent commit.
        let mut conn = self.recorded_conn(&self.pool).await?;
        let mut tx = conn.begin().await?;
        adl2_repo::write_lock(&mut tx).await?;
        let Some(stored) = adl2_repo::find(&mut tx, an_id).await? else {
            return Err(ServiceError::not_found(
                Missing::Artefact,
                format!("ADL2 artefact {an_id}"),
            ));
        };
        let hrid = stored.hrid;
        let is_template = is_template_kind(&stored.kind);
        if is_template {
            // Counted over BOTH storage tiers (see the ADL 1.4 twin): an
            // archived composition's template reference is invisible to the
            // `template_ref` foreign key, and deleting under it would make that
            // object unrestorable.
            let refs = template_repo::template_use_count(&mut tx, &hrid).await?;
            if refs > 0 {
                return Err(ServiceError::conflict(format!(
                    "template '{hrid}' is still referenced by {refs} committed version(s); \
                     delete those compositions before deleting the template"
                )));
            }
        }
        self.adl2_refuse_in_use(&mut tx, &hrid).await?;
        adl2_repo::delete(&mut tx, &hrid).await?;
        if is_template {
            // Deregister the wire address unless the OPT 1.4 store also claims
            // it (`template_ref` is the union of both dialects' addresses).
            template_repo::release_template_ref(&mut tx, &hrid).await?;
        }
        let revision = template_repo::definition_revision(&mut tx).await?;
        self.commit_definition(tx).await?;
        if is_template {
            self.registered_templates.changed();
        }
        // The delete moved the definition revision: the Web Templates compiled
        // from the artefact and the lineage index are dropped here, and on
        // every other replica at its next request (#5948).
        self.definitions.confirm(revision);
        Ok(())
    }

    /// The wire list for `GET /definition/template/adl2`: the ADL2 templates and
    /// OPTs as `TemplateMetadata` objects
    /// (`schemas/definition/TemplateMetadata.yaml`:
    /// `{template_id, concept, archetype_id, created_timestamp}`). `archetype_id`
    /// is the stored `ARCHETYPE_HRID`; `concept` is its concept segment
    /// (`AOM2/master07.05` §Physical Archetype Identifier — the concept derives
    /// from the HRID, so no cADL parse is needed for the list). Lists the
    /// `template` and `operational_template` kinds (the "templates" under
    /// `/definition/template/adl2`), not source archetypes.
    pub(super) async fn adl2_template_list(&self, page: Page) -> Result<Vec<Value>, ServiceError> {
        let (offset, limit) = page_bounds(page);
        Ok(adl2_repo::templates(&self.pool, offset, limit)
            .await?
            .into_iter()
            .map(|(hrid, created)| {
                serde_json::json!({
                    "template_id": hrid,
                    "concept": raw_id_concept(&hrid),
                    "archetype_id": hrid,
                    "created_timestamp": created.to_string(),
                })
            })
            .collect())
    }
}

// ── stateless helpers ─────────────────────────────────────────────────────────

/// Map an ADL2 parse failure to a [`ServiceError::BadRequest`] carrying the
/// joined S-code details — an unparseable source is *syntactically invalid
/// content*, the released `400` branch declared on the upload
/// (`docs/specs/openehr/ITS-REST/specifications/responses/400.yaml`: "the
/// request could not be parsed or is invalid (e.g. … syntactically invalid …
/// content)"). AOM2 validation-phase failures (V-codes) on a *parsed* source
/// are [`ServiceError::ValidationFailed`] instead (see
/// [`FerroEhrService::template_adl2_upload`]), which the template upload answers `400` too.
pub(super) fn syntax_bad_request(errs: &[openehr_adl::error::SyntaxError]) -> ServiceError {
    ServiceError::precondition(format!(
        "syntactically invalid ADL2 content: {}",
        join_syntax_errors(errs)
    ))
}

/// Map an artefact `kind` to the value the storage `kind` column accepts. The
/// AOM2 keyword set includes `template_overlay`, but the storage `kind` domain
/// is `{archetype, template, operational_template}` (our own design — no openEHR
/// spec governs the schema); an overlay is a specialising fragment of a
/// template, so it is stored under `template`. This keeps an ADL2 upload from
/// ever reaching a DB constraint (a malformed upload is refused at validation,
/// never a `500`).
fn store_kind(kind: &str) -> &str {
    match kind {
        "template_overlay" => "template",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use openehr_adl::hrid::{raw_id_lookup_key, raw_id_version};

    use super::{ADL2_CACHE_NS, COMPILING};
    use crate::db::domain::DomainPools;
    use crate::service::FerroEhrService;

    /// A request that waited for another's compile takes what that one kept and does not
    /// ask the store, which this service has none of.
    #[tokio::test]
    async fn a_request_that_waited_finds_the_template_in_the_cache() {
        let pool = sqlx::PgPool::connect_lazy("postgres://localhost/unused").expect("a lazy pool");
        let service = FerroEhrService::new(&DomainPools::from_shared(&pool));
        let id = "openEHR-EHR-COMPOSITION.waited.v1.0.0";
        let compiling = COMPILING.lock().await;
        let mut waiting = Box::pin(service.web_template_adl2_cached(id));
        assert!(futures::poll!(&mut waiting).is_pending());
        let key = format!(
            "{ADL2_CACHE_NS}{}",
            crate::templates::identity::canonical_key(id)
        );
        let xml = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../crates/openehr-its/tests/fixtures/sdk/ips.v0.opt"
        ))
        .expect("a readable template");
        let opt = openehr_its::opt14::from_xml(&xml).expect("the template parses");
        let generation = service.definitions.current();
        let kept = generation
            .web_templates
            .get_or_build(&key, || {
                openehr_sdt::flat::webtemplate::builder::build_web_template(&opt)
            })
            .await
            .expect("the web template builds");
        drop(compiling);
        let found = waiting.await.expect("no store is asked");
        assert!(Arc::ptr_eq(&found, &kept));
        assert_eq!(pool.size(), 0, "no connection was opened");
    }

    use super::*;

    #[test]
    fn template_overlay_folds_into_the_template_storage_kind() {
        // the storage `kind` domain excludes `template_overlay`; it is
        // stored as `template` so an upload never hits the DB CHECK.
        assert_eq!(store_kind("template_overlay"), "template");
        assert_eq!(store_kind("archetype"), "archetype");
        assert_eq!(store_kind("template"), "template");
        assert_eq!(store_kind("operational_template"), "operational_template");
    }

    #[test]
    fn hrid_concept_and_family_extract_from_the_identifier() {
        // The HRID grammar has ONE reading, owned by `openehr_adl::hrid`; this
        // pins that the template-resolution path reads identifiers through it.
        let hrid = "org.example::openEHR-EHR-COMPOSITION.vital_signs.v1.2.3";
        assert_eq!(raw_id_concept(hrid), "vital_signs");
        assert_eq!(
            raw_id_lookup_key(hrid),
            "openehr-ehr-composition.vital_signs"
        );
        assert_eq!(raw_id_version(hrid), "1.2.3");
        // the pre-release qualifier is not part of the release version
        let hrid = "openEHR-EHR-OBSERVATION.lab_result.v2.0.0-rc.1";
        assert_eq!(raw_id_concept(hrid), "lab_result");
        assert_eq!(raw_id_version(hrid), "2.0.0");
    }
}
