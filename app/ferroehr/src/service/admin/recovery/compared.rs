// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether what an object gives access to now is what its newest line says. No
//! specification governs a restore: our own design (#8361).

use crate::withdrawals::access::{EhrAccess, Hold, Restriction, State, same};

/// Whether `now` gives access to nothing `line` does not.
pub(super) fn in_force(line: &State, now: &State) -> bool {
    match (line, now) {
        (line, now) if line.is_erased() && now.is_erased() => true,
        (State::Ehr(line), State::Ehr(now)) => {
            line.created == now.created
                && line
                    .restrictions
                    .iter()
                    .all(|one| now.restrictions.iter().any(|held| restricts_as(one, held)))
                && line
                    .holds
                    .iter()
                    .all(|one| now.holds.iter().any(|held| holds_as(one, held)))
                && (line.objects, &line.overridden) == (now.objects, &now.overridden)
                && status_as(line, now)
                && same_part(line.settings.as_deref(), now.settings.as_deref())
        }
        (State::Party(line), State::Party(now)) => {
            line.created == now.created
                && line.lifecycle_state == now.lifecycle_state
                && match (&line.content, &now.content) {
                    (None, None) => true,
                    (Some(line), Some(now)) => line.allows(now),
                    _ => false,
                }
        }
        _ => false,
    }
}

/// Whether the register holds the request `one` as `held`: a lift that is done again
/// has an instant of its own.
pub(super) fn restricts_as(one: &Restriction, held: &Restriction) -> bool {
    (one.id, one.object, one.lifted_at.is_some())
        == (held.id, held.object, held.lifted_at.is_some())
}

/// Whether the register has the hold `one` as `held`.
pub(super) fn holds_as(one: &Hold, held: &Hold) -> bool {
    (one.id, one.object, one.released_at.is_some())
        == (held.id, held.object, held.released_at.is_some())
}

pub(super) fn status_as(line: &EhrAccess, now: &EhrAccess) -> bool {
    (line.is_queryable, line.is_modifiable) == (now.is_queryable, now.is_modifiable)
        && (line.subject.is_none() || same_part(line.subject.as_deref(), now.subject.as_deref()))
}

/// Whether two parts say the same; one that is `null` is none.
pub(super) fn same_part(one: Option<&str>, other: Option<&str>) -> bool {
    match (
        one.filter(|one| *one != "null"),
        other.filter(|other| *other != "null"),
    ) {
        (None, None) => true,
        (Some(one), Some(other)) => same(one, other),
        _ => false,
    }
}
