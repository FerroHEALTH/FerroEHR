// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The user's display choices, kept in this browser.
//!
//! The viewer holds no store of its own, so the choices live in one
//! cookie that Laravel encrypts and signs on the `web` routes. They outlive
//! a sign-out, as a browser's settings do, and hold nothing about a patient
//! or a token. The theme stays with `@ferrohealth/ui`'s `ThemeProvider`,
//! which keeps it in the browser's local storage so the root view draws the
//! first paint in it. The server writes no prose, so the language decides
//! only which catalog the browser words a page with and the `lang` of the
//! document. No specification governs this: our own design.

use axum::body::Body;
use axum::extract::{FromRequest as _, FromRequestParts};
use http::request::Parts;
use laravel::cookie::Cookie;
use laravel::prelude::*;
use serde::{Deserialize, Serialize};

/// The cookie the choices live in.
pub const COOKIE: &str = "ferroehr_viewer_preferences";

/// A language the viewer ships a catalog for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "lowercase")]
pub enum Locale {
    /// English.
    #[default]
    En,
    /// Dutch.
    Nl,
}

impl Locale {
    /// Every language the viewer ships, in the order the menu lists them.
    pub const ALL: [Self; 2] = [Self::En, Self::Nl];

    /// The BCP 47 tag of the language.
    #[must_use]
    pub const fn tag(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Nl => "nl",
        }
    }

    /// The language `tag` names, when the viewer ships it; a region
    /// subtag is ignored.
    #[must_use]
    pub fn parse(tag: &str) -> Option<Self> {
        let primary = tag.split(['-', '_']).next().unwrap_or_default().trim();
        Self::ALL
            .into_iter()
            .find(|locale| locale.tag().eq_ignore_ascii_case(primary))
    }

    /// The language of `request`: the user's choice, else the first
    /// language of their `Accept-Language` the viewer ships (RFC 9110
    /// §12.5.4), else English.
    #[must_use]
    pub fn of(request: &Request) -> Self {
        Preferences::of(request)
            .language
            .or_else(|| {
                request.header("accept-language").and_then(|value| {
                    value
                        .split(',')
                        .filter_map(|range| range.split(';').next())
                        .find_map(Self::parse)
                })
            })
            .unwrap_or_default()
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Locale {
    type Rejection = laravel::Error;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> laravel::Result<Self> {
        let request = axum::extract::Request::from_parts(parts.clone(), Body::empty());
        let request = Request::from_request(request, &()).await?;
        Ok(Self::of(&request))
    }
}

/// How dense lists are drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "lowercase")]
pub enum Density {
    /// Room around each row.
    #[default]
    Comfortable,
    /// More rows on a screen.
    Compact,
}

/// How a date is written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "lowercase")]
pub enum DateFormat {
    /// The month as a word, `18 Dec 2026`.
    #[default]
    Medium,
    /// ISO 8601, `2026-12-18`.
    Iso,
    /// Digits in the language's order, `18-12-2026`.
    Short,
}

/// A time zone of the bundled IANA database.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Newtype)]
#[serde(try_from = "String", into = "String")]
pub struct TimeZoneName(String);

/// A time zone name the IANA database does not hold.
#[derive(Debug, thiserror::Error)]
#[error("no time zone of the IANA database has this name")]
pub struct UnknownTimeZone;

impl TryFrom<String> for TimeZoneName {
    type Error = UnknownTimeZone;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        match jiff::tz::db().get(&name) {
            Ok(_) => Ok(Self(name)),
            Err(_) => Err(UnknownTimeZone),
        }
    }
}

impl From<TimeZoneName> for String {
    fn from(name: TimeZoneName) -> Self {
        name.0
    }
}

/// The user's choices, each with its default.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Preferences {
    /// The language the user chose, else their browser's.
    pub language: Option<Locale>,
    /// How dense lists are drawn.
    pub density: Density,
    /// How dates are written.
    pub date_format: DateFormat,
    /// The time zone dates are shown in, else the site's.
    pub time_zone: Option<TimeZoneName>,
    /// Whether a single key, `?` or `G` then a letter, acts as a shortcut.
    pub single_key_shortcuts: bool,
    /// The purpose of use the user declares, a code the CDR lists, else the
    /// configured one.
    pub purpose: Option<String>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            language: None,
            density: Density::Comfortable,
            date_format: DateFormat::Medium,
            time_zone: None,
            single_key_shortcuts: true,
            purpose: None,
        }
    }
}

impl Preferences {
    /// The choices `request` carries, or the defaults.
    #[must_use]
    pub fn of(request: &Request) -> Self {
        // NOTE: an unreadable cookie keeps no choice: the browser may hold one this build
        // cannot read, or one that was altered, and the defaults are the answer.
        request
            .cookie(COOKIE)
            .and_then(|value| serde_json::from_str(&value).ok())
            .unwrap_or_default()
    }

    /// The cookie that keeps these choices, for 400 days.
    ///
    /// # Errors
    /// Fails when the choices do not encode, which a plain record of enums
    /// and strings never does.
    pub fn cookie(&self) -> Result<Cookie, serde_json::Error> {
        Ok(Cookie::new(COOKIE, serde_json::to_string(self)?).forever())
    }
}

#[cfg(test)]
mod tests {
    use super::{DateFormat, Density, Locale, Preferences, TimeZoneName};

    #[test]
    fn the_choices_read_back_as_they_were_written() {
        let chosen = Preferences {
            language: Some(Locale::Nl),
            density: Density::Compact,
            date_format: DateFormat::Iso,
            time_zone: Some(
                TimeZoneName::try_from(String::from("Europe/Amsterdam")).expect("a zone"),
            ),
            single_key_shortcuts: false,
            purpose: Some(String::from("TREAT")),
        };
        let written = serde_json::to_string(&chosen).expect("encodes");
        assert_eq!(
            chosen,
            serde_json::from_str::<Preferences>(&written).expect("decodes"),
            "a cookie reads back as the choices it kept"
        );
    }

    #[test]
    fn a_cookie_with_an_unknown_field_or_zone_is_refused() {
        assert!(serde_json::from_str::<Preferences>(r#"{"colour":"red"}"#).is_err());
        assert!(serde_json::from_str::<Preferences>(r#"{"timeZone":"Europe/Atlantis"}"#).is_err());
    }

    #[test]
    fn a_language_tag_is_read_by_its_primary_subtag() {
        assert_eq!(Some(Locale::Nl), Locale::parse("nl-BE"));
        assert_eq!(None, Locale::parse("fr"));
    }
}
