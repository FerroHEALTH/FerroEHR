// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What `ferroehr party-binding refill` prints of the patients no number finds yet
//! (#8881). No openEHR spec governs the operation of a server: our own design.

use anyhow::Context as _;
use ferroehr::service::FerroEhrService;

/// What an operator has to know of the patients a refill closed (#8881); `None` when every
/// number finds its patient. `asked` says whether a patient index is configured.
///
/// # Errors
/// When the party store does not answer.
pub(super) async fn by_refill(
    service: &FerroEhrService,
    asked: bool,
) -> anyhow::Result<Option<String>> {
    let (closed, _) = service
        .pmir_closed_count()
        .await
        .context("counting the patients no number finds yet")?;
    Ok((closed > 0).then(|| told(closed, asked)))
}

/// The text about `closed` patients no number finds yet.
fn told(closed: i64, asked: bool) -> String {
    let opens = if asked {
        "Nothing is to be done: a running server asks the patient index about each and opens them \
         by itself. 4,000 patients with one number each took 13 seconds against an index that \
         answers in 20 milliseconds, which is 17 minutes for 300,000; more numbers or a slower \
         index take longer. `ferroehr pmir list` shows how many are left and who stays closed"
    } else {
        "No [pix] is configured, so nobody asks the patient index about them: configure it, or \
         open each with `ferroehr pmir open-numbers`"
    };
    format!(
        "{closed} patients are not found by their number yet, since the patient index may have \
         taken one away while they were not stored. {opens}. Until then their EHR id, their \
         pseudonym and a care relationship find the record. A contact point that asks by the \
         number gets a 503, and who has the number alone, in an emergency too, finds no record"
    )
}

#[cfg(test)]
mod tests {
    use super::told;

    #[test]
    fn who_opens_them_depends_on_the_index() {
        let asked = told(300, true);
        assert!(asked.contains("300 patients") && asked.contains("by itself"));
        assert!(asked.contains("17 minutes"), "how long: {asked}");
        assert!(!asked.contains('_'), "no placeholder: {asked}");
        let alone = told(300, false);
        assert!(alone.contains("No [pix]") && alone.contains("open-numbers"));
        assert!(!alone.contains("by itself"));
    }
}
