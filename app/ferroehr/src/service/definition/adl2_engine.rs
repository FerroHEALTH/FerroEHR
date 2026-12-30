// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The seam to the `openehr-adl` engine: the stack it runs on, what a stored template
//! compiles to, and the refusals of one it cannot compile.

use openehr_adl::artefact::ArchetypeRepository;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::meta::summarize;
use openehr_adl::opt::{OptError, RawOpt, create_opt, unresolved_constituents};
use openehr_adl::parse::Dialect;
use openehr_adl::validate::catalogue::ValidationCode;
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use openehr_am::v2_4::aom2::archetype::authored_archetype::AuthoredArchetype;
use openehr_base::validate::InvariantViolation;
use openehr_sdt::flat::error::FlatError;
use openehr_sdt::flat::room::MAX_TEMPLATE_BYTES;
use openehr_sdt::flat::webtemplate::builder_v2_4::build_web_template_v2_4;

use tokio::sync::Semaphore;

use crate::error::{ErrorChain, ServiceError, Violation};

use super::adl2_resolution::{parse_stored, repository_of};

/// The refusal of an operational template that cannot be compiled.
pub(super) fn not_compiled(e: OptError) -> ServiceError {
    ServiceError::content_invalid(
        Violation::new(format!(
            "cannot compile operational template: {}",
            ErrorChain::new(&e)
        ))
        .with_source(e),
    )
}

/// Refuses an artefact whose operational template copies more than `repo` allows, or whose
/// Web Template is too large, so that it is never stored. Whatever else keeps it from
/// compiling, as an archetype that is not stored yet, is told when it is used.
///
/// # Errors
/// [`not_compiled`] for [`OptError::TooManyCopies`], [`not_built`] for
/// [`FlatError::TooLarge`].
pub(super) fn within_limits(
    archetype: &Archetype,
    repo: &ArchetypeRepository,
) -> Result<(), ServiceError> {
    let opt = match as_stored(archetype).map_or_else(|| create_opt(archetype, repo), Ok) {
        Ok(opt) => opt,
        Err(e @ OptError::TooManyCopies(_)) => return Err(not_compiled(e)),
        Err(_) => return Ok(()),
    };
    match build_web_template_v2_4(
        &opt.template,
        &opt.prohibited_attributes,
        MAX_TEMPLATE_BYTES,
    ) {
        Err(e @ FlatError::TooLarge { .. }) => {
            Err(not_built(&summarize(archetype).archetype_id, e))
        }
        Ok(_) | Err(_) => Ok(()),
    }
}

/// The refusal of an ADL2 template with no Web Template.
pub(super) fn not_built(template_id: &str, e: FlatError) -> ServiceError {
    ServiceError::content_invalid(
        Violation::new(format!(
            "ADL2 template {template_id} could not be built into a WebTemplate: {}",
            ErrorChain::new(&e)
        ))
        .with_source(e),
    )
}

/// What a stored `operational_template` holds: it is served as it is and never compiled,
/// and names no prohibited attribute.
fn as_stored(archetype: &Archetype) -> Option<RawOpt> {
    match archetype {
        Archetype::AuthoredArchetype(authored) => match authored.as_ref() {
            AuthoredArchetype::OperationalTemplate(opt) => Some(RawOpt {
                template: opt.as_ref().clone(),
                prohibited_attributes: Vec::new(),
            }),
            _ => None,
        },
        Archetype::TemplateOverlay(_) => None,
    }
}

/// Compiles the stored `source` to its operational template (OPT2 master03) against
/// `sources`, every stored artefact.
///
/// # Errors
///
/// - The stored source does not parse → `Internal` (`500`; a stored source
///   was engine-valid at upload, so this is a server fault).
/// - A constituent archetype the template needs is not stored →
///   `ValidationFailed` (`422`), one `VARXR` violation per missing
///   archetype id ([`missing_constituents`]).
/// - The OPT cannot be compiled otherwise (a cyclic constituent reference,
///   a lineage or nesting past the engine bound) → `Unprocessable` (`422`).
pub(super) fn compiled(source: &str, sources: &[String]) -> Result<RawOpt, ServiceError> {
    let archetype = parse_artefact(source, Dialect::Adl2).map_err(|errs| {
        ServiceError::exception(format!(
            "stored ADL2 source no longer parses: {}",
            join_syntax_errors(&errs)
        ))
    })?;
    if let Some(opt) = as_stored(&archetype) {
        return Ok(opt);
    }
    let repo = repository_of(sources.iter().filter_map(|source| parse_stored(source)));
    create_opt(&archetype, &repo).map_err(|e| {
        let missing = match &e {
            OptError::UnresolvedReference(_) => unresolved_constituents(&archetype, &repo),
            _ => Vec::new(),
        };
        if missing.is_empty() {
            not_compiled(e)
        } else {
            missing_constituents(&missing)
        }
    })
}

/// The syntax errors of one source, as one text.
pub(super) fn join_syntax_errors(errs: &[openehr_adl::error::SyntaxError]) -> String {
    errs.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}

/// The refusal of a stored template whose constituent archetypes `missing`
/// are not stored: one `VARXR` violation per archetype id, the id alone as
/// its message, so a client can name and offer each one.
///
/// AOM2 VARXR (`AM/docs/AOM2/master04.5-constraint_model-class_definitions.adoc`
/// §Validity Rules: `C_ARCHETYPE_ROOT`) requires every external reference to
/// resolve in the repository, and the `422` is the ITS-REST semantic refusal
/// (`ITS-REST/specifications/responses/422.yaml`). The message carrying the
/// bare id is no openEHR spec's: our own design.
pub(super) fn missing_constituents(missing: &[String]) -> ServiceError {
    ServiceError::ValidationFailed(
        missing
            .iter()
            .map(|id| InvariantViolation::at(ValidationCode::Varxr.mnemonic(), id.clone()))
            .collect(),
    )
}

/// The stack the AOM engine runs on.
///
/// The engine recurses over the artefact and the stored repository, past a
/// tokio worker's 2 MiB stack (#3062). The reservation is virtual: pages are
/// committed only as the stack grows.
const ENGINE_STACK_BYTES: usize = 256 * 1024 * 1024;

/// How many tasks run on the engine's stack at once.
///
/// One compile at its limit holds copies of 32 MiB as JSON several times over, and the
/// Helm chart gives the container 1 GiB for everything (our own design). Whoever has
/// the turn only computes: a caller reads what it needs from the database before.
static TURN: Semaphore = Semaphore::const_new(1);

/// Run `f` on a dedicated thread with [`ENGINE_STACK_BYTES`] of stack and await
/// its result without blocking the runtime. One runs at a time; the others wait their turn.
///
/// # Errors
/// [`ServiceError::Internal`] when the thread cannot be spawned or ends without
/// delivering a result (a panic inside `f` surfaces as that, never as an abort
/// of the process).
pub(super) async fn on_engine_stack<T, F>(f: F) -> Result<T, ServiceError>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let turn = crate::db::acquire::awaiting(TURN.acquire())
        .await
        .map_err(|e| ServiceError::internal("waiting for the ADL2 engine", e))?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("adl2-engine".to_owned())
        .stack_size(ENGINE_STACK_BYTES)
        .spawn(move || {
            // The receiver is gone only when the request was cancelled, in
            // which case the result has no reader left.
            let result = f();
            // The turn ends with the work, also when its request is gone.
            drop(turn);
            drop(tx.send(result));
        })
        .map_err(|e| ServiceError::internal("spawning the ADL2 engine thread", e))?;
    rx.await
        .map_err(|e| ServiceError::internal("the ADL2 engine thread ended without a result", e))
}
