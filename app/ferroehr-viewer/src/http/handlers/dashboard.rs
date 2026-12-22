// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET /`: the dashboard. Its reads run at once and each stands alone.

use std::collections::BTreeMap;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp, ToSpan as _};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::cdr::dashboard::{COMMITTED, COMPOSITIONS, EHRS, EHRS_SINCE, TemplateKind};
use crate::cdr::query::Scope;
use crate::cdr::{Cdr, CdrError, Credential};
use crate::config::Site;
use crate::views::dashboard::{Dashboard, Day, Ehrs, Server, StoredQueries, Templates};
use crate::views::part::Part;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/", show);
}

/// The days the commit chart covers, today among them.
pub const DAYS: i8 = 14;

/// The dashboard page.
pub async fn show(cdr: Inject<Cdr>, site: Inject<Site>, Signed(credential): Signed) -> Page {
    let zone = TimeZone::get(&site.time_zone).unwrap_or(TimeZone::UTC);
    let now = laravel::now().timestamp();
    let today = now.to_zoned_datetime(zone.clone()).date();
    let none = BTreeMap::<&str, String>::new();
    let (ehrs, compositions, adl14, adl2, stored, committed, status) = tokio::join!(
        ehrs(&cdr, &credential, now),
        cdr.count(&credential, Scope::Population, COMPOSITIONS, &none),
        cdr.templates(&credential, TemplateKind::Adl14),
        cdr.templates(&credential, TemplateKind::Adl2),
        cdr.stored_queries(&credential),
        committed(&cdr, &credential, today, &zone),
        cdr.status(),
    );
    let templates = adl14.and_then(|adl14| adl2.map(|adl2| Templates::of(&adl14, &adl2)));
    let dashboard = Dashboard {
        ehrs: Part::of("ehrs", ehrs, |ehrs| ehrs),
        compositions: Part::of("compositions", compositions, |total| total),
        templates: Part::of("templates", templates, |templates| templates),
        stored_queries: Part::of("stored queries", stored, |list| StoredQueries::of(&list)),
        committed: Part::of("committed", committed, |days| days),
        server: Part::of("status", status, |status| Server {
            status: status.status,
            release: status.server_version,
            rest_api: status.openehr_rest_api_version,
        }),
    };
    inertia::render("Dashboard", props! { dashboard => dashboard })
}

/// The EHRs, and those created in the seven days before `now`.
async fn ehrs(cdr: &Cdr, credential: &Credential, now: Timestamp) -> Result<Ehrs, CdrError> {
    let since = BTreeMap::from([(
        "since",
        now.saturating_sub(SignedDuration::from_hours(7 * 24))
            .map_err(|_bound| CdrError::Shape)?
            .to_string(),
    )]);
    let none = BTreeMap::<&str, String>::new();
    let (total, this_week) = tokio::join!(
        cdr.count(credential, Scope::Population, EHRS, &none),
        cdr.count(credential, Scope::Population, EHRS_SINCE, &since),
    );
    Ok(Ehrs {
        total: total?,
        this_week: this_week?,
    })
}

/// The compositions committed on each of the [`DAYS`] days up to `today`,
/// each day bounded by its midnights in `zone`.
async fn committed(
    cdr: &Cdr,
    credential: &Credential,
    today: Date,
    zone: &TimeZone,
) -> Result<Vec<Day>, CdrError> {
    let mut days = Vec::new();
    for back in (0..DAYS).rev() {
        let day = today.saturating_sub(i64::from(back).days());
        let from = day
            .to_zoned_datetime(zone.clone())
            .map_err(|_bound| CdrError::Shape)?;
        let to = day
            .saturating_add(1.day())
            .to_zoned_datetime(zone.clone())
            .map_err(|_bound| CdrError::Shape)?;
        days.push((day, from.timestamp(), to.timestamp()));
    }
    let counts = days.iter().map(|(day, from, to)| {
        let bounds = BTreeMap::from([("from", from.to_string()), ("to", to.to_string())]);
        async move {
            Ok::<Day, CdrError>(Day {
                day: day.to_string(),
                committed: cdr
                    .count(credential, Scope::Population, COMMITTED, &bounds)
                    .await?,
            })
        }
    });
    futures::future::try_join_all(counts).await
}
