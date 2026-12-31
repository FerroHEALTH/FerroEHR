// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `ferroehr dump` and `ferroehr load`: the whole repository to an archive on
//! this machine's file system, and an archive into a repository.
//!
//! No openEHR spec governs the archive, its formats or its segments: our own
//! design.

use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::dump_load::ArchiveProgress;
use ferroehr::service::admin::types::{CompressionFormat, ExportFormat, ExportSpec};
use ferroehr::service::operator::Act;
use ferroehr::system_log::event::{EventActionCode, ObjectClass};

use crate::operator::Operator;

/// The operator input of `ferroehr dump`.
#[derive(Debug, Clone, clap::Args)]
pub struct DumpArgs {
    /// The directory the archive is written in, on this machine. One that
    /// holds an archive is refused.
    #[arg(value_name = "DIRECTORY")]
    pub location: PathBuf,
    /// How each version's content is written: `openehr_canonical_json` in the
    /// segments, or `openehr_canonical_xml` as one ITS-XML document each.
    #[arg(long, value_name = "FORMAT", default_value = "openehr_canonical_json",
          value_parser = logical_format)]
    pub logical_format: ExportFormat,
    /// Pack the archive as `zip` or `7z`; unset, it is a directory of files.
    #[arg(long, value_name = "FORMAT", value_parser = compression)]
    pub compression: Option<CompressionFormat>,
    /// How large a segment grows before the next begins, in kB.
    #[arg(long, value_name = "KB", default_value_t = 1024,
          value_parser = clap::value_parser!(i32).range(1..))]
    pub segment_split_size: i32,
    /// Who runs it.
    #[command(flatten)]
    pub operator: Operator,
}

/// The operator input of `ferroehr load`.
#[derive(Debug, Clone, clap::Args)]
pub struct LoadArgs {
    /// The directory `ferroehr dump` wrote, on this machine. Its container and
    /// format are read from the archive.
    #[arg(value_name = "DIRECTORY")]
    pub location: PathBuf,
    /// Load this EHR, party or relationship though it was erased here; repeat it for
    /// each one. An erased record that is not named is left out.
    #[arg(long, value_name = "ID")]
    pub bring_back: Vec<uuid::Uuid>,
    /// Load an archive that does not say which EHRs are under a restriction of processing, a
    /// hold on a result or an objection to research. They load open to every reader.
    #[arg(long)]
    pub marks_unknown: bool,
    /// Who runs it.
    #[command(flatten)]
    pub operator: Operator,
}

/// The logical format `name` names.
fn logical_format(name: &str) -> Result<ExportFormat, String> {
    member(name, ExportFormat::ALL.iter().map(|format| format.as_str()))
}

/// The compression `name` names.
fn compression(name: &str) -> Result<CompressionFormat, String> {
    member(
        name,
        CompressionFormat::ALL.iter().map(|format| format.as_str()),
    )
}

/// The member of an enumeration `name` names, or the refusal listing `all`.
fn member<T: FromStr<Err = ()>>(
    name: &str,
    all: impl Iterator<Item = &'static str>,
) -> Result<T, String> {
    name.parse()
        .map_err(|()| format!("expected one of {}", all.collect::<Vec<_>>().join(", ")))
}

/// How often a running dump or load says how far it is.
const PROGRESS_EVERY: Duration = Duration::from_secs(10);

/// Says on stderr how far the work is, at most every [`PROGRESS_EVERY`].
#[expect(
    clippy::print_stderr,
    reason = "the subcommand says how far it is (.claude/rules/reliability.md §tools)"
)]
fn progress() -> impl Fn(ArchiveProgress) + Send + Sync {
    let said = Mutex::new(Instant::now());
    move |done| {
        let mut said = said.lock().unwrap_or_else(PoisonError::into_inner);
        if said.elapsed() < PROGRESS_EVERY {
            return;
        }
        *said = Instant::now();
        let of = done
            .ehrs_total
            .map_or_default(|total| format!(" of {total}"));
        eprintln!("{}{of} EHRs, {} parties", done.ehrs, done.parties);
    }
}

/// `ferroehr dump`: writes every EHR and party to the archive.
///
/// # Errors
/// A location that holds an archive or cannot be written, or a failure of the
/// store.
#[expect(
    clippy::print_stderr,
    reason = "the subcommand says what it did (.claude/rules/reliability.md §tools)"
)]
pub async fn dump(
    args: &DumpArgs,
    file: Option<&Path>,
    sets: &[(String, String)],
) -> anyhow::Result<()> {
    let location = location(&args.location)?;
    let spec = ExportSpec {
        logical_format: Some(args.logical_format),
        compression_format: args.compression,
        segment_split_size: args.segment_split_size,
    };
    let act = Act {
        operation: "admin_dump",
        action: EventActionCode::Read,
        object: ObjectClass::ApplicationActivity,
        object_id: Some(location.to_owned()),
    };
    let done = crate::operator::run(&args.operator, file, sets, async |session, _| {
        let told = progress();
        let work = async {
            let prepared = FerroEhrService::prepare_export(location, &spec)?;
            session.service.run_export(prepared, &told).await
        };
        session.act(act, work).await.context("the dump")
    })
    .await?;
    eprintln!(
        "dumped {} EHRs and {} parties to {location}",
        done.progress.ehrs, done.progress.parties
    );
    let marked = done.marked;
    eprintln!(
        "of these EHRs, {} are under a restriction of processing, {} have a result held from the \
         person and {} an objection to research; a load puts each in force again",
        marked.restricted, marked.withheld, marked.objected
    );
    if done.erased_before > 0 {
        eprintln!(
            "{} of these EHRs were erased before this database was restored and are still in it, \
             so they are in the archive too: erase them, remove the archive and dump again",
            done.erased_before
        );
    }
    Ok(())
}

/// `ferroehr load`: stores what the archive holds and prints, as JSON, each
/// entity that did not load or that loaded with a remark.
///
/// # Errors
/// A location that holds no archive this server reads, a failure of the
/// store, or an entity that did not load; the others stay loaded.
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "the reports are the subcommand's output (.claude/rules/reliability.md §tools)"
)]
pub async fn load(
    args: &LoadArgs,
    file: Option<&Path>,
    sets: &[(String, String)],
) -> anyhow::Result<()> {
    let location = location(&args.location)?;
    let act = Act {
        operation: "admin_load",
        action: EventActionCode::Create,
        object: ObjectClass::ApplicationActivity,
        object_id: Some(location.to_owned()),
    };
    let done = crate::operator::run(&args.operator, file, sets, async |session, _| {
        let told = progress();
        let service = &session.service;
        let work = Box::pin(service.as_one_act(async {
            let prepared = FerroEhrService::prepare_load(location)?
                .bringing_back(args.bring_back.iter().copied())
                .with_marks_unknown(args.marks_unknown);
            service.run_load(prepared, &told).await
        }));
        session.act(act, work).await.context("the load")
    })
    .await?;
    let all: Vec<_> = done.reports.iter().chain(&done.erased).collect();
    println!("{}", serde_json::to_string_pretty(&all)?);
    let failed = done
        .reports
        .iter()
        .filter(|report| !report.dump_status)
        .count();
    eprintln!(
        "read {} EHRs and {} parties from {location}; {failed} did not load, {} left out \
         because they were erased here",
        done.progress.ehrs,
        done.progress.parties,
        done.erased.len()
    );
    if done.marks_unknown > 0 {
        eprintln!(
            "the archive does not say which of the {} EHRs it stored are under a restriction of \
             processing, a hold on a result or an objection to research: ask the source, and set \
             each again",
            done.marks_unknown
        );
    }
    anyhow::ensure!(failed == 0, "{failed} entities did not load");
    let unmatched = args
        .bring_back
        .iter()
        .filter(|id| !done.brought_back.contains(id));
    let unmatched: Vec<String> = unmatched.map(ToString::to_string).collect();
    anyhow::ensure!(
        unmatched.is_empty(),
        "--bring-back names what the archive does not hold or what was not erased here: {}",
        unmatched.join(", ")
    );
    Ok(())
}

/// The location as the service and the record name it.
///
/// # Errors
/// A path that is no UTF-8 text, or blank.
fn location(path: &Path) -> anyhow::Result<&str> {
    let named = path
        .to_str()
        .with_context(|| format!("{} is no UTF-8 path", path.display()))?;
    anyhow::ensure!(!named.trim().is_empty(), "DIRECTORY names no location");
    Ok(named)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::location;

    #[test]
    fn a_blank_location_is_refused() {
        assert!(location(Path::new("   ")).is_err());
        assert_eq!(
            location(Path::new("/srv/dump")).expect("a path"),
            "/srv/dump"
        );
    }
}
