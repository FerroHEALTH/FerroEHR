// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Adding a relationship to a stored party (RM `PARTY.relationships`), with
//! the days it holds.

use jiff::civil::Date;
use openehr_base::containers::NonEmptyVec;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date::DvDate;
use openehr_rm::v1_2::data_types::quantity::dv_interval::DvInterval;
use openehr_rm::v1_2::demographic::party::Party;

use crate::cdr::party_edit::editable;
use crate::cdr::party_write::{Referred, relationship};

/// The first and last days a relationship holds, either end open when `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Period {
    /// The first day.
    pub from: Option<Date>,
    /// The last day.
    pub to: Option<Date>,
}

impl Period {
    /// The `time_validity` of the period, `None` when both ends are open. An
    /// open end is not included (BASE `Interval`, the invariants
    /// `Lower_included_valid` and `Upper_included_valid`).
    fn validity(self) -> Option<DvInterval<DvDate>> {
        let day = |date: Date| DvDate {
            normal_status: None,
            normal_range: None,
            other_reference_ranges: None,
            magnitude_status: None,
            accuracy: None,
            value: date.to_string(),
        };
        (self.from.is_some() || self.to.is_some()).then(|| DvInterval {
            lower: self.from.map(day),
            upper: self.to.map(day),
            lower_unbounded: self.from.is_none(),
            upper_unbounded: self.to.is_none(),
            lower_included: self.from.is_some(),
            upper_included: self.to.is_some(),
        })
    }
}

/// Adds the relationship `name` with `target` over `period` to the stored
/// `party` whose container is `source`, keeping everything it holds.
#[must_use]
pub fn related(
    mut party: Party,
    source: &Referred,
    target: &Referred,
    name: &str,
    period: Period,
) -> Party {
    let added = relationship(source, target, name, period.validity());
    match editable(&mut party).relationships {
        Some(held) => held.push(added),
        none => *none = Some(NonEmptyVec::of(added)),
    }
    party
}
