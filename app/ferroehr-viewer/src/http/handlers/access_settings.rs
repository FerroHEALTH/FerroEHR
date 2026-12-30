// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's access settings, drawn and changed.
//!
//! `GET /patients/{ehr_id}/access` draws the directives of the current
//! `EHR_ACCESS` with the versions of it, `GET .../access/edit` the form that
//! changes them, and `PUT /patients/{ehr_id}/access` commits the next
//! version.
//!
//! The path holds the EHR id the CDR minted and nothing else. The CDR reads
//! the settings only to the parties that may commit them, and answers the
//! rest as if the record held none; the page draws that answer as the
//! CDR's status. A commit keeps every member of the settings and of each
//! kept directive it does not edit, so the controller's marking and
//! exclusions travel unchanged, as the CDR's writer gate requires (draft
//! access control, Reading and Writing the Settings). No directive name or
//! note reaches a log line.

use axum::Extension;
use axum::extract::Path;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::{Sometimes, invalid};
use openehr_base::containers::NonEmptyVec;
use openehr_base::serde_support::OpenSubtype;
use openehr_base::v1_3::base_types::identification::terminology_id::TerminologyId;
use openehr_rm::draft::access_control::access_control::access_directive::AccessDirective;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date_time::DvDateTime;
use openehr_rm::v1_2::data_types::quantity::dv_interval::DvInterval;
use openehr_rm::v1_2::data_types::text::code_phrase::CodePhrase;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use openehr_rm::v1_2::data_types::text::dv_text::{DvText, DvTextData};
use openehr_rm::v1_2::ehr::ehr_access::EhrAccess;
use openehr_term::codes::AuditChangeType;
use uuid::Uuid;

use crate::cdr::composition::VersionUid;
use crate::cdr::contribute::{Audit, Change};
use crate::cdr::lifecycle::chosen_or_kept;
use crate::cdr::parties::text_of;
use crate::cdr::{Cdr, CdrError, Credential};
use crate::config::Site;
use crate::http::handlers::lost_answer::{Attempt, InState, Writer, committer};
use crate::http::handlers::record::header_beside;
use crate::http::handlers::status::version_refused;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::access_settings::{ACCESS_DIRECTIVES, Settings, directive_settings};
use crate::views::composition::revisions;
use crate::views::part::Part;
use crate::views::user::Signed;

/// The access settings write, as the log names it.
const SAVE_ACCESS: &str = "save the EHR access settings";

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/patients/{ehr_id}/access", show);
    route.get("/patients/{ehr_id}/access/edit", edit);
    route.put("/patients/{ehr_id}/access", update);
}

/// The kinds of directive the form adds, the `access directive kind` codes
/// of a directive of an EHR (draft access control, `ACCESS_DIRECTIVE.kind`).
const KINDS: [&str; 4] = ["consent", "restriction", "opt_out", "delegation"];

/// The effects a directive has, the codes of `HL7_ConsentProvisionType`.
const EFFECTS: [&str; 2] = ["permit", "deny"];

/// One directive as the form posts it.
#[laravel::input]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DirectiveInput {
    /// The position of the stored directive the row keeps, `None` for a
    /// directive the form adds.
    #[serde(default)]
    kept: Option<usize>,
    /// The directive's name.
    #[validate(required.message("name"))]
    name: String,
    /// The kind of an added directive.
    #[serde(default)]
    #[validate(one_of(KINDS).message("kind"))]
    kind: Option<String>,
    /// The effect of an added directive, `permit` or `deny`.
    #[serde(default)]
    #[validate(one_of(EFFECTS).message("effect"))]
    effect: Option<String>,
    /// The first day an added directive is in force.
    from: Sometimes<Option<Date>>,
    /// The last day an added directive is in force.
    until: Sometimes<Option<Date>>,
    /// `emergency_override`.
    emergency: bool,
}

/// The next version of the settings as the form posts it.
#[laravel::input]
#[serde(rename_all = "camelCase")]
#[validate(anyone)]
pub struct AccessInput {
    /// The version the form was drawn from, the one the commit replaces.
    #[validate(required.message("version"))]
    version: String,
    /// The directives of the next version, in their order. They are always
    /// posted, since settings without one restrict nothing.
    #[validate(distinct(kept).message("kept"))]
    directives: Vec<DirectiveInput>,
    /// Why the settings change, the version's audit description.
    #[validate(
        required.message("reason"),
        max_length(500).message("reasonLength")
    )]
    reason: String,
}

impl std::fmt::Debug for DirectiveInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectiveInput")
            .field("kept", &self.kept)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for AccessInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccessInput")
            .field("directives", &self.directives.len())
            .finish_non_exhaustive()
    }
}

/// `GET /patients/{ehr_id}/access`: the record's access directives and the
/// versions of its `EHR_ACCESS`, newest first.
///
/// # Errors
/// Fails with a `404` when the CDR holds no EHR `ehr_id`.
pub async fn show(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
) -> laravel::Result<Page> {
    let (head, access, history) = futures::join!(
        cdr.record_apart(&credential, ehr_id),
        cdr.ehr_access(&credential, ehr_id),
        cdr.ehr_access_history(&credential, ehr_id),
    );
    let record = header_beside(head, false)?;
    Ok(inertia::render(
        "Record/Access",
        props! {
            ehrId => ehr_id,
            record => record,
            settings => Part::of("EHR access", read(access), |settings| settings),
            revisions => Part::of("EHR access history", history, |history| revisions(&history)),
            now => jiff::Timestamp::now().to_string(),
        },
    ))
}

/// `GET /patients/{ehr_id}/access/edit`: the form that commits the next
/// version of the record's access directives.
///
/// # Errors
/// Fails with a `404` when the CDR holds no EHR `ehr_id`.
pub async fn edit(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
) -> laravel::Result<Page> {
    let (head, access) = futures::join!(
        cdr.record_apart(&credential, ehr_id),
        cdr.ehr_access(&credential, ehr_id),
    );
    let record = header_beside(head, false)?;
    Ok(inertia::render(
        "Record/AccessEdit",
        props! {
            ehrId => ehr_id,
            record => record,
            settings => Part::of("EHR access", read(access), |settings| settings),
            now => jiff::Timestamp::now().to_string(),
        },
    ))
}

/// The settings of `access` as the pages draw them; settings the view model
/// cannot read are the CDR's answer of an unexpected shape.
fn read(access: Result<EhrAccess, CdrError>) -> Result<Settings, CdrError> {
    access.and_then(|access| Settings::of(&access).map_err(|_unread| CdrError::Shape))
}

/// `PUT /patients/{ehr_id}/access`: commits the posted directives as the
/// version after the one the form was drawn from.
///
/// # Errors
/// Fails validation with `version` when a newer version was saved since the
/// form was drawn, with `directives` or a field of its row for a directive the
/// form cannot commit,
/// with `lifecycle` for settings whose state no new version keeps, with
/// `scheme` for settings of another scheme, and with `cdr` for any other
/// refusal or failure of the CDR.
pub async fn update(
    cdr: Inject<Cdr>,
    site: Inject<Site>,
    (Signed(credential), Extension(held), provider): Writer,
    Path(ehr_id): Path<Uuid>,
    Valid(input): Valid<AccessInput>,
) -> laravel::Result<Redirect> {
    let reason = input.reason.trim();
    let Ok(replaced) = input.version.parse::<VersionUid>() else {
        invalid!(version => "stale");
    };
    // A row names the directive it keeps by its position in the version the form was drawn from.
    let shown = match cdr.ehr_access_version(&credential, ehr_id, &replaced).await {
        Ok(shown) => shown,
        Err(error) => return version_refused(&error, SAVE_ACCESS),
    };
    let Some(access) = shown.content else {
        invalid!(version => "stale");
    };
    let Some(state) = chosen_or_kept(shown.state, None) else {
        invalid!(lifecycle => "lifecycle");
    };
    let Some(by) = committer(&held, &provider) else {
        invalid!(cdr => "refused:401");
    };
    // The CDR refuses the name of an account it knows by its `PERSON`.
    let known = if by.is_account() {
        match cdr.known(&credential).await {
            Ok(known) => known,
            Err(error) => return version_refused(&error, SAVE_ACCESS),
        }
    } else {
        None
    };
    let zone = TimeZone::get(&site.time_zone).unwrap_or(TimeZone::UTC);
    let access = edited(access, &input.directives, &zone)?;
    let audit = Audit {
        committer: by.stated(known),
        kind: AuditChangeType::Modification,
        description: Some(reason.to_owned()),
    };
    let next = Change {
        kind: AuditChangeType::Modification,
        replaces: Some(replaced),
        state,
        data: Some(access.clone()),
    };
    let contribution = match audit.contribution(vec![next]) {
        Ok(contribution) => contribution,
        Err(error) => return version_refused(&error, SAVE_ACCESS),
    };
    let attempt = Attempt {
        by: Some(by),
        replaces: &input.version,
        change: AuditChangeType::Modification,
        reason: Some(reason),
    };
    if let Err(error) = cdr
        .replace_ehr_access(&credential, ehr_id, &contribution)
        .await
        && attempt
            .landed(
                &error,
                &InState::sent(&access, state),
                cdr.ehr_access_history(&credential, ehr_id),
                |version| committed(&cdr, &credential, ehr_id, version),
            )
            .await
            .is_none()
    {
        return version_refused(&error, SAVE_ACCESS);
    }
    Ok(Redirect::to(format!("/patients/{ehr_id}/access")).with(NOTICE, "accessSaved"))
}

/// The `EHR_ACCESS` of the record `ehr_id` that `version` holds.
async fn committed(
    cdr: &Cdr,
    credential: &Credential,
    ehr_id: Uuid,
    version: String,
) -> Result<InState<EhrAccess>, CdrError> {
    let uid: VersionUid = version.parse().map_err(|_no_version_id| CdrError::Shape)?;
    InState::held(cdr.ehr_access_version(credential, ehr_id, &uid).await?)
}

/// `access` with its directives replaced by `rows`: a kept row carries its
/// stored directive with the name and emergency override the form posts, an
/// added row a new directive, and every other member of the settings stays
/// as stored.
///
/// # Errors
/// Fails validation with `scheme` when `access` holds no access directive
/// settings, and with `directives` for a row the form cannot commit.
fn edited(
    mut access: EhrAccess,
    rows: &[DirectiveInput],
    zone: &TimeZone,
) -> laravel::Result<EhrAccess> {
    let Some(Ok(mut settings)) = access
        .settings
        .as_ref()
        .filter(|settings| settings.type_name() == ACCESS_DIRECTIVES)
        .map(directive_settings)
    else {
        invalid!(scheme => "other");
    };
    let stored = settings
        .directives
        .take()
        .map_or_default(NonEmptyVec::into_vec);
    let node = stored.first().map_or_else(
        || String::from("at0001"),
        |directive| directive.archetype_node_id.clone(),
    );
    let mut directives = Vec::with_capacity(rows.len());
    for row in rows {
        let name = row.name.trim();
        let directive = match row.kept {
            Some(position) => {
                let Some(directive) = stored.get(position) else {
                    invalid!(directives => "kept");
                };
                let mut directive = directive.clone();
                if text_of(&directive.name).trim() != name {
                    directive.name = text(name);
                }
                directive.emergency_override = row.emergency;
                directive
            }
            None => added(row, name, &node, zone)?,
        };
        directives.push(directive);
    }
    settings.directives = NonEmptyVec::new(directives).ok();
    let Ok(settings) = openehr_its::json::from_canonical_json::<OpenSubtype>(
        &openehr_its::json::to_canonical_json(&settings),
    ) else {
        invalid!(scheme => "other");
    };
    access.settings = Some(settings);
    Ok(access)
}

/// A `DV_TEXT` of `value`.
fn text(value: &str) -> DvText {
    DvText::DvText(DvTextData {
        value: value.to_owned(),
        hyperlink: None,
        formatting: None,
        mappings: None,
        language: None,
        encoding: None,
    })
}

/// A `DV_CODED_TEXT` of `code` in `terminology`, its text the code.
fn coded(code: &str, terminology: &str) -> DvCodedText {
    DvCodedText {
        value: code.to_owned(),
        hyperlink: None,
        formatting: None,
        mappings: None,
        language: None,
        encoding: None,
        defining_code: CodePhrase {
            terminology_id: TerminologyId {
                value: terminology.to_owned(),
            },
            code_string: code.to_owned(),
            preferred_term: None,
        },
    }
}

/// The directive `row` adds, named `name`, at the archetype node `node`.
///
/// A restriction and an opt-out deny (`Restriction_denies`,
/// `Opt_out_denies_whole_record`), and its period runs from the start of
/// `from` to the end of `until` in the site's time zone `zone`.
///
/// # Errors
/// Fails validation with `directives` for a row without a kind or an effect,
/// a restriction or opt-out that permits, or a period that ends before it
/// starts.
fn added(
    row: &DirectiveInput,
    name: &str,
    node: &str,
    zone: &TimeZone,
) -> laravel::Result<AccessDirective> {
    let Some(kind) = row.kind.as_deref() else {
        invalid!(directives => "kind");
    };
    let Some(effect) = row.effect.as_deref() else {
        invalid!(directives => "effect");
    };
    if matches!(kind, "restriction" | "opt_out") && effect != "deny" {
        invalid!(directives => "effect");
    }
    // A period the form does not state is none it left open.
    let (Sometimes::Present(from), Sometimes::Present(until)) = (row.from, row.until) else {
        invalid!(directives => "period");
    };
    let time_validity = if from.is_some() || until.is_some() {
        Some(period(from, until, zone)?)
    } else {
        None
    };
    Ok(AccessDirective {
        name: text(name),
        archetype_node_id: node.to_owned(),
        uid: None,
        links: None,
        archetype_details: None,
        feeder_audit: None,
        kind: coded(kind, "openehr_access"),
        effect: coded(effect, "HL7_ConsentProvisionType"),
        applies_to: None,
        operations: None,
        purposes: None,
        data: None,
        time_validity,
        emergency_override: row.emergency,
        exceptions: None,
        instructed_by: None,
        instructed: None,
        legal_grounds: None,
        evidence: None,
        identifiers: None,
        details: None,
    })
}

/// The `DV_INTERVAL<DV_DATE_TIME>` from the start of `from` to the end of
/// `until` in `zone`, open where a day is not given.
///
/// # Errors
/// Fails validation with `directives` when `until` is before `from` or a day
/// has no start in `zone`.
fn period(
    from: Option<Date>,
    until: Option<Date>,
    zone: &TimeZone,
) -> laravel::Result<DvInterval<DvDateTime>> {
    if let (Some(from), Some(until)) = (from, until)
        && until < from
    {
        invalid!(directives => "period");
    }
    let start = |day: Date| {
        zone.to_timestamp(day.at(0, 0, 0, 0))
            .map(|start| DvDateTime {
                normal_status: None,
                normal_range: None,
                other_reference_ranges: None,
                magnitude_status: None,
                accuracy: None,
                value: start.to_string(),
            })
    };
    let Ok(lower) = from.map(start).transpose() else {
        invalid!(directives => "period");
    };
    let Ok(upper) = until.map(|day| day.tomorrow().and_then(start)).transpose() else {
        invalid!(directives => "period");
    };
    Ok(DvInterval {
        lower_unbounded: lower.is_none(),
        upper_unbounded: upper.is_none(),
        lower_included: lower.is_some(),
        upper_included: false,
        lower,
        upper,
    })
}
