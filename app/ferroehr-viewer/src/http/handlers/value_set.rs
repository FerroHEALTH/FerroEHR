// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A value set's page: `GET /terminology/value-sets/{value_set_id}` draws
//! its codes and whether it holds the code the query names.
//!
//! A value set id and a code of a terminology are no patient data, so both
//! travel in the address and a check can be linked.

use axum::extract::{Path, Query};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::Deserialize;

use crate::cdr::Cdr;
use crate::cdr::terminology::SERVER;
use crate::views::part::Part;
use crate::views::patients::Window;
use crate::views::user::Signed;
use crate::views::value_set::{Check, Codes, ValueSetPage};

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/terminology/value-sets/{value_set_id}", show);
}

/// The terminology a value set is read from when the address names none, the
/// one every CDR answers for.
pub(crate) const OPENEHR: &str = "openehr";

/// What a `GET` asks of the value set.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ValueSetQuery {
    /// The terminology it is read from.
    pub terminology: Option<String>,
    /// A code to check against it.
    pub code: Option<String>,
    /// The zero-based page of its codes.
    pub page: Option<u32>,
    /// The page size.
    pub size: Option<u16>,
}

/// `asked` without the blanks around it, `None` when nothing is left.
pub(crate) fn filled(asked: Option<String>) -> Option<String> {
    asked
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

/// `GET /terminology/value-sets/{value_set_id}`: the value set's page.
pub async fn show(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(value_set_id): Path<String>,
    Query(query): Query<ValueSetQuery>,
) -> Page {
    let window = Window::new(query.page, query.size);
    // NOTE: FHIR R4B valueset.html `url`: a value set of a terminology server is named by a URL,
    // and the openEHR terminology's own sets by a name.
    let terminology = filled(query.terminology).unwrap_or_else(|| {
        String::from(if value_set_id.contains("://") {
            SERVER
        } else {
            OPENEHR
        })
    });
    let (codes, check) = futures::future::join(
        cdr.value_set(&credential, &terminology, &value_set_id),
        async {
            let code = filled(query.code)?;
            let held = cdr
                .value_set_holds(&credential, &terminology, &value_set_id, &code)
                .await;
            Some(Check {
                code,
                held: Part::of("value set check", held, |held| held),
            })
        },
    )
    .await;
    let set = ValueSetPage {
        codes: Part::of("value set", codes, |extract| Codes::of(extract, window)),
        id: value_set_id,
        terminology,
        check,
    };
    inertia::render("ValueSet", props! { set => set })
}
