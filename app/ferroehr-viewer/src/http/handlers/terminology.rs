// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The terminology pages.
//!
//! `GET /terminology` looks a code or a text up, `GET /terminology/hierarchy`
//! walks a concept's parents and children and tests one code under another,
//! and `GET /terminology/value-sets` lists the value sets.
//!
//! A code, a text of a terminology and a value set are no patient data, so
//! they travel in the address and a page can be linked.

use axum::extract::Query;
use futures::future::{join, join_all};
use http::StatusCode;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::Deserialize;

use crate::cdr::terminology::SERVER;
use crate::cdr::{Cdr, CdrError, Credential};
use crate::http::handlers::value_set::{OPENEHR, filled};
use crate::views::part::Part;
use crate::views::patients::Window;
use crate::views::terminology::{
    Hierarchy, LookUp, Matches, Relation, Test, ValueSetRow, ValueSetRows, ValueSets,
};
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/terminology", look_up);
    route.get("/terminology/hierarchy", hierarchy);
    route.get("/terminology/value-sets", value_sets);
}

/// The value sets one page of the list holds; each one's codes are counted
/// by a read of its own.
const LISTED: u16 = 10;

/// What a `GET` asks of the look-up.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LookUpQuery {
    /// The code system.
    pub system: Option<String>,
    /// The code or text sought.
    pub q: Option<String>,
    /// The concept opened.
    pub code: Option<String>,
    /// The zero-based page of the matches.
    pub page: Option<u32>,
    /// The page size.
    pub size: Option<u16>,
}

/// `GET /terminology`: the concepts a code or a text matches, and one of
/// them. A term that is a code itself opens its concept.
pub async fn look_up(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Query(query): Query<LookUpQuery>,
) -> Page {
    let system = filled(query.system).unwrap_or_else(|| String::from(OPENEHR));
    let window = Window::new(query.page, query.size);
    let term = filled(query.q);
    let opened = filled(query.code);
    let matches = async {
        let term = term.as_deref()?;
        let offset = window.index.saturating_mul(u32::from(window.size));
        let found = cdr
            .concepts(&credential, &system, term, offset, window.size)
            .await;
        Some(Part::of("concept search", found, |found| Matches {
            rows: found.concepts,
            total: found.total,
            index: window.index,
            size: window.size,
        }))
    };
    let concept = async {
        if let Some(code) = &opened {
            let read = cdr.concept(&credential, &system, code).await;
            return Some(Part::of("concept", read, |concept| concept));
        }
        let term = term
            .as_deref()
            .filter(|term| !term.contains(char::is_whitespace))?;
        match cdr.concept(&credential, &system, term).await {
            // NOTE: our own design, a term that is no code is a text, which the search answers.
            Err(error) if error.refused() == Some(StatusCode::NOT_FOUND) => None,
            read => Some(Part::of("concept", read, |concept| concept)),
        }
    };
    let (matches, concept) = join(matches, concept).await;
    let look_up = LookUp {
        system,
        term: term.unwrap_or_default(),
        matches,
        concept,
    };
    inertia::render("Terminology", props! { terminology => look_up })
}

/// What a `GET` asks of the hierarchy.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HierarchyQuery {
    /// The code system.
    pub system: Option<String>,
    /// The concept opened.
    pub code: Option<String>,
    /// The first code of the test.
    pub a: Option<String>,
    /// The second code of the test.
    pub b: Option<String>,
}

/// How `a` relates to `b` in `system`.
///
/// # Errors
/// Returns the error of the first test the CDR refused or failed.
async fn relation(
    cdr: &Cdr,
    credential: &Credential,
    system: &str,
    a: &str,
    b: &str,
) -> Result<Relation, CdrError> {
    if a == b {
        return Ok(Relation::Same);
    }
    let (below, above) = join(
        cdr.subsumes(credential, system, b, a),
        cdr.subsumes(credential, system, a, b),
    )
    .await;
    Ok(match (below?, above?) {
        (true, _) => Relation::Below,
        (false, true) => Relation::Above,
        (false, false) => Relation::Neither,
    })
}

/// `GET /terminology/hierarchy`: a concept between its parents and its
/// children, and how two codes relate.
pub async fn hierarchy(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Query(query): Query<HierarchyQuery>,
) -> Page {
    let system = filled(query.system).unwrap_or_else(|| String::from(OPENEHR));
    let code = filled(query.code);
    let codes = filled(query.a).zip(filled(query.b));
    let concept = async {
        let read = cdr.concept(&credential, &system, code.as_deref()?).await;
        Some(Part::of("concept", read, |concept| concept))
    };
    let test = async {
        let (a, b) = codes?;
        let read = relation(&cdr, &credential, &system, &a, &b).await;
        Some(Test {
            relation: Part::of("subsumption test", read, |relation| relation),
            a,
            b,
        })
    };
    let (concept, test) = join(concept, test).await;
    let hierarchy = Hierarchy {
        system,
        code: code.unwrap_or_default(),
        concept,
        test,
    };
    inertia::render("TerminologyHierarchy", props! { hierarchy => hierarchy })
}

/// What a `GET` asks of the value set list.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ValueSetsQuery {
    /// `openehr` for the openEHR terminology's own; the terminology server's
    /// otherwise.
    pub from: Option<String>,
    /// The text the titles start with.
    pub title: Option<String>,
    /// The page, as the one before it named it.
    pub cursor: Option<String>,
}

/// `GET /terminology/value-sets`: a page of the value sets, each with the
/// number of its codes.
pub async fn value_sets(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Query(query): Query<ValueSetsQuery>,
) -> Page {
    let server = filled(query.from).as_deref() != Some(OPENEHR);
    let terminology = if server { SERVER } else { OPENEHR };
    let title = filled(query.title);
    let cursor = filled(query.cursor);
    let listed = cdr
        .value_sets(
            &credential,
            terminology,
            title.as_deref(),
            cursor.as_deref(),
            LISTED,
        )
        .await;
    let listing = match listed {
        Ok(listed) => {
            let rows = listed.value_sets.into_iter().map(|set| async {
                let counted = cdr
                    .value_set_count(&credential, terminology, &set.value_set_id)
                    .await;
                ValueSetRow {
                    codes: match Part::of("value set count", counted, |count| count) {
                        Part::Read { value } => value,
                        Part::Failed { .. } => None,
                    },
                    id: set.value_set_id,
                    title: set.title,
                    version: set.version,
                }
            });
            Ok(ValueSetRows {
                rows: join_all(rows).await,
                total: listed.total,
                cursor: listed.cursor,
            })
        }
        Err(error) => Err(error),
    };
    let sets = ValueSets {
        server,
        title: title.unwrap_or_default(),
        later: cursor.is_some(),
        listing: Part::of("value set list", listing, |listing| listing),
    };
    inertia::render("ValueSets", props! { sets => sets })
}
