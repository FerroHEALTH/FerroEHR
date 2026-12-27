// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `ferroehr access-log erase`: an entry of the access log goes before its
//! retention ends, on the ground of the law that orders it (#5128).
//!
//! No openEHR spec governs the access log: our own design.

use std::path::Path;

use ferroehr::service::operator::Act;
use ferroehr::system_log::event::{EventActionCode, ObjectClass};
use openehr_base::containers::NonEmptyVec;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use serde::Deserialize;

use crate::operator::{Operator, document};

/// What an erasure is, for a refusal of one that does not read.
const ERASURE: &str = "an erasure: a JSON object of uid, the entry's, and grounds, one or more \
                       DV_CODED_TEXT naming the provisions that order it";

/// The entry to erase and the provisions that order it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Erasure {
    uid: String,
    grounds: NonEmptyVec<DvCodedText>,
}

/// Replaces the entry `text` names by its tombstone and prints that.
///
/// # Errors
/// An erasure that does not read, no such entry, one that was removed before,
/// a local audit store that is off, or a failure of the store.
#[expect(
    clippy::print_stdout,
    reason = "the tombstone is the subcommand's output (.claude/rules/reliability.md §tools)"
)]
pub(super) async fn run(
    text: &str,
    operator: &Operator,
    file: Option<&Path>,
    sets: &[(String, String)],
) -> anyhow::Result<()> {
    let Erasure { uid, grounds } = document(text, ERASURE)?;
    let act = Act {
        operation: "admin_access_log_erase",
        action: EventActionCode::Delete,
        object: ObjectClass::ApplicationActivity,
        object_id: None,
    };
    let tombstone = crate::operator::run(operator, file, sets, async |session, _| {
        let work = session.service.erase_access_log_entry(&uid, grounds);
        Ok(Box::pin(session.act(act, work)).await?)
    })
    .await?;
    println!("{}", serde_json::to_string_pretty(&tombstone)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{ERASURE, Erasure};
    use crate::operator::document;

    const UID: &str = "0193f1a2-7c1e-7b4a-9f00-2c6d1e8b5a01";
    const GROUND: &str = r#"{"_type":"DV_CODED_TEXT","value":"court order","defining_code":
        {"terminology_id":{"value":"local"},"code_string":"court-order"}}"#;

    /// `erasure` with its placeholders filled in, read as a file is.
    fn read(erasure: &str) -> anyhow::Result<Erasure> {
        let erasure = erasure.replace("UID", UID).replace("GROUND", GROUND);
        document(&erasure, ERASURE)
    }

    #[test]
    fn an_erasure_names_its_entry_and_a_coded_ground() {
        let erasure = read(r#"{"uid":"UID","grounds":[GROUND]}"#).expect("an erasure");
        assert_eq!(erasure.uid, UID);
    }

    #[test]
    fn an_erasure_without_an_entry_or_a_coded_ground_is_refused() {
        for refused in [
            r#"{"uid":"UID"}"#,
            r#"{"uid":"UID","grounds":[]}"#,
            r#"{"uid":"UID","grounds":["court-order"]}"#,
            r#"{"grounds":[GROUND]}"#,
        ] {
            assert!(read(refused).is_err(), "{refused}");
        }
    }
}
