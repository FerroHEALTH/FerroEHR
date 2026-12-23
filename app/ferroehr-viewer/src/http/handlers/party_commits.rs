// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A party's Contributions tab.
//!
//! `GET /parties/{uid}/contributions` lists the changes the party and its
//! members committed to compositions.
//!
//! The members are the persons with a live membership of the party. The query
//! string holds the days and the page alone, and the CDR logs each record a
//! page names, so only the page asked for is read.

use std::collections::BTreeSet;

use axum::extract::{Path, Query};
use jiff::ToSpan as _;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::Deserialize;
use uuid::Uuid;

use crate::cdr::party::Rows;
use crate::cdr::party_commits::Between;
use crate::cdr::{Cdr, CdrError, Credential};
use crate::config::Site;
use crate::http::handlers::care_one::cdr_day;
use crate::http::handlers::party::read;
use crate::views::part::Part;
use crate::views::party::{PartyPage, Tab};
use crate::views::party_care::members;
use crate::views::party_commits::{ChangeList, Contributions, Days, Row};
use crate::views::patients::Window;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/parties/{uid}/contributions", contributions);
}

/// The days and the page the tab reads.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DaysQuery {
    /// The first day, six days before the last when absent.
    from: Option<Date>,
    /// The last day, today when absent.
    to: Option<Date>,
    /// The zero-based page.
    page: Option<u32>,
    /// The page size.
    size: Option<u16>,
}

impl DaysQuery {
    /// The days asked for: a week up to `today` for the ones left out, and
    /// the last day alone for a first day after it.
    fn days(&self, today: Date) -> Days {
        let to = self.to.unwrap_or(today);
        let from = self.from.unwrap_or_else(|| to.saturating_sub(6.days()));
        Days {
            from: from.min(to),
            to,
        }
    }
}

/// `GET /parties/{uid}/contributions`: a page of the changes the party and
/// its members committed on the days asked for.
pub async fn contributions(
    cdr: Inject<Cdr>,
    site: Inject<Site>,
    Signed(credential): Signed,
    Path(uid): Path<Uuid>,
    Query(query): Query<DaysQuery>,
) -> Page {
    let zone = TimeZone::get(&site.time_zone).unwrap_or(TimeZone::UTC);
    let today = laravel::now()
        .timestamp()
        .to_zoned_datetime(zone.clone())
        .date();
    let days = query.days(today);
    let window = Window::new(query.page, query.size);
    let page = match read(&cdr, &credential, uid).await {
        Ok((_, header)) => {
            let read = changes(&cdr, &credential, uid, (days, zone), window).await;
            PartyPage {
                contributions: Some(Contributions {
                    days,
                    changes: Part::of("party contributions", read, |list| list),
                }),
                ..PartyPage::new(Tab::Contributions, Part::Read { value: header })
            }
        }
        Err(failure) => PartyPage::new(Tab::Contributions, Part::Failed { failure }),
    };
    inertia::render("Party", props! { party => page })
}

/// The page `window` of the changes the party `uid` and its members
/// committed on `days`, whole days of the time zone beside them.
async fn changes(
    cdr: &Cdr,
    credential: &Credential,
    uid: Uuid,
    (days, zone): (Days, TimeZone),
    window: Window,
) -> Result<ChangeList, CdrError> {
    let start = |day: Date| {
        day.to_zoned_datetime(zone.clone())
            .map(|start| start.timestamp())
            .map_err(|_bound| CdrError::Shape)
    };
    let between = Between {
        from: start(days.from)?,
        until: start(days.to.saturating_add(1.day()))?,
    };
    let party = uid.to_string();
    let memberships = cdr.memberships(credential, &party).await?;
    let committers: BTreeSet<String> = members(&memberships, cdr_day())
        .into_iter()
        .map(str::to_owned)
        .chain([party])
        .collect();
    let rows = Rows {
        offset: u64::from(window.index).saturating_mul(u64::from(window.size)),
        limit: u64::from(window.size),
    };
    let read = cdr
        .changes_by(credential, &committers, between, rows)
        .await?;
    Ok(ChangeList {
        more: read.len() >= usize::from(window.size),
        rows: read.into_iter().map(Row::from).collect(),
        index: window.index,
        size: window.size,
    })
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::{Days, DaysQuery};

    #[test]
    fn the_days_left_out_are_the_week_up_to_today() {
        let today = date(2026, 12, 23);
        let days = |from, to| {
            DaysQuery {
                from,
                to,
                ..DaysQuery::default()
            }
            .days(today)
        };
        let of = |from, to| Days { from, to };
        assert_eq!(days(None, None), of(date(2026, 12, 17), today));
        let (first, last) = (date(2026, 11, 1), date(2026, 11, 30));
        assert_eq!(days(Some(first), Some(last)), of(first, last));
        assert_eq!(days(Some(last), Some(first)), of(first, first));
    }
}
