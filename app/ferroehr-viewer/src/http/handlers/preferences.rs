// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The user's choices (`crate::preferences`): the Preferences page, its
//! save, and the language the user menu switches.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::preferences::{DateFormat, Density, Locale, Preferences, TimeZoneName};

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/preferences", show);
    route.put("/preferences", update);
}

/// The language a user chose in the user menu.
#[laravel::input]
#[validate(anyone)]
#[derive(Debug)]
pub struct LanguageInput {
    /// One of the languages the viewer ships.
    #[validate(required.message("language"))]
    locale: Locale,
}

/// Everything the Preferences page saves.
#[laravel::input]
#[serde(rename_all = "camelCase")]
#[validate(anyone)]
#[derive(Debug)]
pub struct PreferencesInput {
    /// One of the languages the viewer ships.
    #[validate(required.message("language"))]
    language: Locale,
    /// How dense lists are drawn.
    #[validate(required.message("density"))]
    density: Density,
    /// How dates are written.
    #[validate(required.message("dateFormat"))]
    date_format: DateFormat,
    /// A time zone of the IANA database, else the site's.
    time_zone: Option<TimeZoneName>,
    /// Whether single keys act as shortcuts.
    #[validate(required.message("singleKeyShortcuts"))]
    single_key_shortcuts: bool,
}

/// `GET /preferences`: the user's choices, which the shared props carry.
pub async fn show() -> Page {
    inertia::render("Preferences", props! {})
}

/// `PUT /preferences`: keeps the user's choices and goes back.
///
/// # Errors
/// Fails with a `500` when the choices do not encode.
pub async fn update(Valid(input): Valid<PreferencesInput>) -> laravel::Result<Redirect> {
    let chosen = Preferences {
        language: Some(input.language),
        density: input.density,
        date_format: input.date_format,
        time_zone: input.time_zone,
        single_key_shortcuts: input.single_key_shortcuts,
    };
    Ok(Redirect::back()
        .with(NOTICE, "preferencesSaved")
        .with_cookie(chosen.cookie()?))
}

/// `PUT /language`: keeps the user's language and goes back.
///
/// # Errors
/// Fails validation when the language is not one the viewer ships, and
/// with a `500` when the choices do not encode.
pub async fn language(request: Request) -> laravel::Result<Redirect> {
    let input: LanguageInput = request.validate().await?;
    let chosen = Preferences {
        language: Some(input.locale),
        ..Preferences::of(&request)
    };
    Ok(Redirect::back().with_cookie(chosen.cookie()?))
}
