// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `ferroehr definitions …`: definitions stored from files before `serve`,
//! definitions deleted, and one repaired.
//!
//! A deployment that maps its professionals to demographic parties needs the
//! party templates in the definition store at boot, before any client can
//! upload them, so it loads them with this step first. Each file goes through
//! the upload path of its format and a file already stored with the same text
//! is left alone, so the step runs at every start. A definition is deleted only
//! while nothing uses it. No openEHR spec governs either: our own design.

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use clap::Subcommand;
use ferroehr::error::ServiceError;
use ferroehr::service::FerroEhrService;
use ferroehr::service::definition::load::{Loaded, SourceFormat};
use ferroehr::service::operator::Act;
use ferroehr::system_log::event::{EventActionCode, ObjectClass};
use openehr_its::rest::stored_query::{QualifiedQueryName, QueryVersion};

use crate::operator::Operator;

/// `ferroehr definitions …` subcommands.
#[derive(Debug, Subcommand)]
pub enum DefinitionsCmd {
    /// Store each file in the definition store, in the order given, with the
    /// validation and versioning of the REST upload, then exit. An `.opt`
    /// file is an OPT 1.4 template and an `.adls` file an ADL 2 archetype or
    /// template, whose parents and slot fillers come before it. A file whose
    /// id is stored with the same text is left alone; one stored with other
    /// text is refused.
    Load {
        /// The definition files.
        #[arg(required = true, value_name = "PATH")]
        paths: Vec<PathBuf>,
    },
    /// Delete an OPT 1.4 template. Refused while a stored version uses it or
    /// the party mapping names it.
    DeleteTemplate {
        /// The `template_id`, in any case.
        #[arg(value_name = "TEMPLATE_ID")]
        id: String,
        /// Who runs it.
        #[command(flatten)]
        operator: Operator,
    },
    /// Delete an ADL 1.4 archetype.
    DeleteArchetype {
        /// The archetype id, in any case.
        #[arg(value_name = "ARCHETYPE_ID")]
        id: String,
        /// Who runs it.
        #[command(flatten)]
        operator: Operator,
    },
    /// Delete an ADL 2 archetype, template or operational template. Refused
    /// while a stored version uses it or another artefact needs it.
    DeleteArtefact {
        /// The artefact's full id, in any case.
        #[arg(value_name = "ARTEFACT_ID")]
        id: String,
        /// Who runs it.
        #[command(flatten)]
        operator: Operator,
    },
    /// Delete one version of a stored query. Its other versions stay.
    DeleteQuery {
        /// The query's qualified name, in any case.
        #[arg(value_name = "NAME")]
        name: QualifiedQueryName,
        /// The version, as `major.minor.patch`.
        #[arg(value_name = "VERSION")]
        version: QueryVersion,
        /// Who runs it.
        #[command(flatten)]
        operator: Operator,
    },
    /// Derive the id and the parent of a stored ADL 2 artefact from its stored
    /// source again, where one of them does not read. The source stays as it is.
    /// Refused when nothing differs or the source does not read either.
    RepairArtefact {
        /// The id it is stored under, in any case.
        #[arg(value_name = "ARTEFACT_ID")]
        id: String,
        /// Who runs it.
        #[command(flatten)]
        operator: Operator,
    },
}

/// The format a definition file's extension names: `.opt` for OPT 1.4 and
/// `.adls` for ADL 2 (AM ADL2 `master07.02-adl_conventions.adoc`: the source
/// file of an archetype has the extension `.adls`).
///
/// # Errors
/// Any other extension.
pub fn format_of(path: &Path) -> anyhow::Result<SourceFormat> {
    match path.extension().and_then(std::ffi::OsStr::to_str) {
        Some(extension) if extension.eq_ignore_ascii_case("opt") => Ok(SourceFormat::Opt14),
        Some(extension) if extension.eq_ignore_ascii_case("adls") => Ok(SourceFormat::Adl2),
        _ => anyhow::bail!(
            "{} is neither an OPT 1.4 template (.opt) nor an ADL 2 source (.adls)",
            path.display()
        ),
    }
}

/// Loads each of `paths` into `service`, in order, and names what each did.
///
/// # Errors
/// A file that cannot be read or has no known extension, or a refusal of the
/// store; the files before it stay stored.
#[expect(
    clippy::print_stdout,
    reason = "the definitions subcommand's PURPOSE is console output \
              (.claude/rules/reliability.md §tools)"
)]
pub async fn load(service: &FerroEhrService, paths: &[PathBuf]) -> anyhow::Result<()> {
    for path in paths {
        let format = format_of(path)?;
        let source = tokio::fs::read_to_string(path)
            .await
            .with_context(|| format!("reading {}", path.display()))?;
        // NOTE: our own design, PostgreSQL holds the character in no text (PostgreSQL 18,
        // "Character Types"), so the file is named before the store refuses it.
        anyhow::ensure!(
            !source.contains('\0'),
            "{} holds the character U+0000, which no text can hold",
            path.display()
        );
        let loaded = service
            .definition_load(format, &source)
            .await
            .with_context(|| format!("loading {}", path.display()))?;
        match loaded {
            Loaded::Stored(id) => println!("stored {id} from {}", path.display()),
            Loaded::Unchanged(id) => println!("unchanged {id} from {}", path.display()),
        }
    }
    Ok(())
}

/// `ferroehr definitions …`.
///
/// # Errors
/// The configuration does not load or validate, the database cannot be
/// reached or prepared, the terminology server cannot be built, or
/// [`load`] fails.
pub async fn run(
    cmd: &DefinitionsCmd,
    file: Option<&Path>,
    sets: &[(String, String)],
) -> anyhow::Result<()> {
    match cmd {
        DefinitionsCmd::Load { paths } => {
            let config = ferroehr::config::load(file, sets)?;
            config.validate()?;
            let pools = crate::pools::connect(&config, crate::pools::Opening::OneShot).await?;
            let service = crate::attach_terminology(
                FerroEhrService::new(&pools).with_spec_profile(config.deployment.spec_profile),
                &config,
            )?;
            load(&service, paths).await
        }
        DefinitionsCmd::DeleteTemplate { id, operator } => {
            let act = act("admin_template_delete", ObjectClass::Template, id.clone());
            delete(operator, act, file, sets, async |service| {
                service.admin_template_delete(id).await
            })
            .await
        }
        DefinitionsCmd::DeleteArchetype { id, operator } => {
            let operation = "definition_archetype_adl14_delete";
            let act = act(operation, ObjectClass::Template, id.clone());
            delete(operator, act, file, sets, async |service| {
                service.delete_archetype(id).await
            })
            .await
        }
        DefinitionsCmd::DeleteArtefact { id, operator } => {
            let operation = "definition_artefact_adl2_delete";
            let act = act(operation, ObjectClass::Template, id.clone());
            delete(operator, act, file, sets, async |service| {
                service.delete_artefact(id).await
            })
            .await
        }
        DefinitionsCmd::DeleteQuery {
            name,
            version,
            operator,
        } => {
            let id = format!("{name}/{version}");
            let act = act("admin_query_delete", ObjectClass::Query, id);
            delete(operator, act, file, sets, async |service| {
                service.admin_query_delete(name, *version).await
            })
            .await
        }
        DefinitionsCmd::RepairArtefact { id, operator } => repair(operator, id, file, sets).await,
    }
}

/// What the deletion of the definition `id` is recorded as.
const fn act(operation: &'static str, object: ObjectClass, id: String) -> Act {
    Act {
        operation,
        action: EventActionCode::Delete,
        object,
        object_id: Some(id),
    }
}

/// Deletes the definition `act` names with `work`, and says on stderr that it
/// is gone.
///
/// # Errors
/// As [`crate::operator::run`], and a refusal of the store.
#[expect(
    clippy::print_stderr,
    reason = "the subcommand says what it did (.claude/rules/reliability.md §tools)"
)]
async fn delete(
    operator: &Operator,
    act: Act,
    file: Option<&Path>,
    sets: &[(String, String)],
    work: impl AsyncFnOnce(&FerroEhrService) -> Result<(), ServiceError>,
) -> anyhow::Result<()> {
    let id = act.object_id.clone().unwrap_or_default();
    crate::operator::run(operator, file, sets, async |session, _| {
        Ok(session.act(act, work(&session.service)).await?)
    })
    .await?;
    eprintln!("deleted {id}");
    Ok(())
}

/// Repairs the ADL 2 artefact stored under `id`, and says on stderr what it is
/// stored under now.
///
/// # Errors
/// As [`crate::operator::run`], and a refusal of the store.
#[expect(
    clippy::print_stderr,
    reason = "the subcommand says what it did (.claude/rules/reliability.md §tools)"
)]
async fn repair(
    operator: &Operator,
    id: &str,
    file: Option<&Path>,
    sets: &[(String, String)],
) -> anyhow::Result<()> {
    let act = Act {
        operation: "definition_artefact_adl2_repair",
        action: EventActionCode::Update,
        object: ObjectClass::Template,
        object_id: Some(id.to_owned()),
    };
    let repaired = crate::operator::run(operator, file, sets, async |session, _| {
        Ok(session
            .act(act, session.service.repair_artefact(id))
            .await?)
    })
    .await?;
    eprintln!("repaired {repaired}");
    Ok(())
}
