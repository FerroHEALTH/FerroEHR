// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `ferroehr party …`: the physical deletion of a demographic party.
//!
//! ITS-REST deletes a party logically only, so an erasure (Regulation (EU)
//! 2016/679 Art. 17) is an operator's act: our own design.

use std::path::{Path, PathBuf};

use clap::Subcommand;
use ferroehr::ids::VoId;
use ferroehr::service::admin::types::PartyErased;
use ferroehr::service::operator::Act;
use ferroehr::system_log::event::{EventActionCode, ObjectClass};
use ferroehr::versioning::committer::with_committer;

use crate::operator::{Operator, ids, text};

/// `ferroehr party …` subcommands.
#[derive(Debug, Subcommand)]
pub enum PartyCmd {
    /// Physically delete one party with every version of it and of each
    /// relationship that names it. It cannot be undone. The access records
    /// that name the party stay. Of a party that was deleted here before, it
    /// deletes the relationships that still name it.
    Delete {
        /// The file with the party's container id; `-` reads standard input.
        #[arg(long, value_name = "FILE", default_value = "-")]
        id: PathBuf,
        /// Who runs it.
        #[command(flatten)]
        operator: Operator,
    },
}

/// What the deletion of `party` took.
fn told(party: VoId, erased: &PartyErased) -> String {
    match (erased.held, erased.relationships) {
        (true, _) => format!("deleted the party {party} and the relationships that name it"),
        (false, 0) => format!("the party {party} was deleted before, and no relationship names it"),
        (false, taken) => format!(
            "the party {party} was deleted before; relationships that still named it, deleted \
             now: {taken}"
        ),
    }
}

/// Runs `ferroehr party delete` and says on stderr what is gone.
///
/// # Errors
/// Anything but one id, an id that is no party, or a failure of the store.
#[expect(
    clippy::print_stderr,
    reason = "the subcommand says what it did (.claude/rules/reliability.md §tools)"
)]
pub async fn run(
    cmd: &PartyCmd,
    file: Option<&Path>,
    sets: &[(String, String)],
) -> anyhow::Result<()> {
    let PartyCmd::Delete { id, operator } = cmd;
    let named: Vec<VoId> = ids(&text(id).await?)?;
    let [party] = *named.as_slice() else {
        anyhow::bail!("name one party: nothing is deleted");
    };
    let act = Act {
        operation: "admin_party_delete",
        action: EventActionCode::Delete,
        object: ObjectClass::Demographic,
        object_id: Some(party.to_string()),
    };
    let (erased, beside) = crate::operator::run(operator, file, sets, async |session, _| {
        let beside = with_committer(
            Some(session.identity().clone()),
            session.service.records_beside(party),
        )
        .await?;
        let work = session.service.physical_party_delete(party);
        Ok((session.act(act, work).await?, beside))
    })
    .await?;
    eprintln!("{}", told(party, &erased));
    if erased.in_doubt {
        eprintln!(
            "a record in doubt can still hold documents of this person: `ferroehr pmir list` \
             names it"
        );
    }
    for ehr in beside {
        eprintln!(
            "the patient index held this person and the patient of the EHR {ehr} for one, which \
             no administrator had approved: that record stays, and can hold documents of this \
             person"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{PartyErased, VoId, told};

    #[test]
    fn a_party_deleted_before_is_told_with_how_many_still_named_it() {
        let party = VoId(uuid::Uuid::nil());
        let said = |held, relationships| {
            let in_doubt = false;
            let erased = PartyErased {
                held,
                relationships,
                in_doubt,
            };
            told(party, &erased)
        };
        assert!(said(true, 2).starts_with("deleted the party"));
        assert!(said(false, 0).ends_with("deleted before, and no relationship names it"));
        assert!(said(false, 3).ends_with("deleted now: 3"));
    }
}
