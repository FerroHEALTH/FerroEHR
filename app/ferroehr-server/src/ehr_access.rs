// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `ferroehr ehr-access repair`: new settings for an EHR its own unreadable
//! `EHR_ACCESS` settings hold closed (#4853).
//!
//! No openEHR spec governs FerroEHR's access-control scheme: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 10): EHR_ACCESS.settings is the RM-mandated \
              open slot (RM ehr access_control_settings.adoc, implementation-dependent by \
              specification)"
)]

use std::path::{Path, PathBuf};

use clap::Subcommand;
use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::service::operator::Act;
use ferroehr::system_log::event::{EventActionCode, ObjectClass};
use serde::Deserialize;

use crate::operator::{Operator, document, text};

/// `ferroehr ehr-access …` subcommands.
#[derive(Debug, Subcommand)]
pub enum EhrAccessCmd {
    /// Replace the settings of an EHR held closed by `EHR_ACCESS` settings
    /// that do not parse, and print the version that commits. An EHR whose
    /// settings parse is refused: a CONTRIBUTION changes those.
    Repair {
        /// The file with the repair, a JSON object of `ehr_id` and `settings`,
        /// the whole new `EHR_ACCESS.settings` object; `-` reads standard
        /// input.
        #[arg(long, value_name = "FILE", default_value = "-")]
        input: PathBuf,
        /// Who runs it.
        #[command(flatten)]
        operator: Operator,
    },
}

/// What a repair is, for a refusal of one that does not read.
const REPAIR: &str = "a repair: a JSON object of ehr_id and settings, the whole new \
                      EHR_ACCESS.settings object";

/// The EHR and its new settings.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Repair {
    ehr_id: EhrId,
    settings: serde_json::Map<String, serde_json::Value>,
}

/// Runs `ferroehr ehr-access repair` and prints the EHR and its new
/// `EHR_ACCESS` version.
///
/// # Errors
/// A repair that does not read, no such EHR, one whose settings parse,
/// settings that break a rule, each named, or a failure of the store.
#[expect(
    clippy::print_stdout,
    reason = "the version is the subcommand's output (.claude/rules/reliability.md §tools)"
)]
pub async fn run(
    cmd: &EhrAccessCmd,
    file: Option<&Path>,
    sets: &[(String, String)],
) -> anyhow::Result<()> {
    let EhrAccessCmd::Repair { input, operator } = cmd;
    let Repair { ehr_id, settings } = document(&text(input).await?, REPAIR)?;
    let act = Act {
        operation: "admin_ehr_access_repair",
        action: EventActionCode::Update,
        object: ObjectClass::ApplicationActivity,
        object_id: None,
    };
    let repaired = crate::operator::run(operator, file, sets, async |session, _| {
        let work = session
            .service
            .repair_ehr_access_settings(ehr_id, settings.into());
        Ok(session
            .act(act, work)
            .await
            .map_err(ServiceError::flattened)?)
    })
    .await?;
    let answer = serde_json::json!({ "ehr_id": repaired.ehr_id, "version_uid": repaired.uid });
    println!("{}", serde_json::to_string_pretty(&answer)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{REPAIR, Repair};
    use crate::operator::document;

    const EHR: &str = "3fa85f64-5717-4562-b3fc-2c963f66afa6";

    /// `repair` with its `EHR` placeholder filled in, read as a file is.
    fn read(repair: &str) -> anyhow::Result<Repair> {
        document(&repair.replace("EHR", EHR), REPAIR)
    }

    #[test]
    fn a_repair_names_an_ehr_and_its_settings() {
        let repair = read(r#"{"ehr_id":"EHR","settings":{"_type":"X"}}"#).expect("a repair");
        assert_eq!(repair.ehr_id.to_string(), EHR);
        assert_eq!(repair.settings.len(), 1);
    }

    #[test]
    fn a_repair_without_an_ehr_or_a_settings_object_is_refused() {
        for refused in [
            r#"{"ehr_id":"EHR"}"#,
            r#"{"ehr_id":"EHR","settings":null}"#,
            r#"{"ehr_id":"EHR","settings":[]}"#,
            r#"{"ehr_id":"somebody","settings":{}}"#,
            r#"{"settings":{}}"#,
        ] {
            assert!(read(refused).is_err(), "{refused}");
        }
    }
}
