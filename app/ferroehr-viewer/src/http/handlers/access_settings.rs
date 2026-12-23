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

use std::collections::{BTreeMap, BTreeSet};

use axum::extract::Path;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;
use openehr_base::containers::NonEmptyVec;
use openehr_base::serde_support::OpenSubtype;
use openehr_rm::draft::access_control::access_control::access_directive::AccessDirective;
use openehr_rm::v1_2::ehr::ehr_access::EhrAccess;
use uuid::Uuid;

use crate::cdr::access_coverage::DataCode;
use crate::cdr::access_directive::{Covers, Days, Kind, Named, NewDirective, Term, text};
use crate::cdr::access_settings::Covering;
use crate::cdr::dashboard::Adl;
use crate::cdr::parties::{PartyKind, text_of};
use crate::cdr::status::{MODIFICATION, audit_details};
use crate::cdr::{Cdr, CdrError, Credential};
use crate::config::Site;
use crate::http::handlers::record::header;
use crate::http::handlers::status::version_refused;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::access_settings::{
    ACCESS_DIRECTIVES, DataChoice, DataChoices, DocumentKind, Settings, directive_settings,
    named_objects,
};
use crate::views::composition::revisions;
use crate::views::marks::Choice;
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

/// A party of an added directive, as the party search offered it.
#[laravel::input]
#[serde(deny_unknown_fields)]
pub struct PartyInput {
    /// Its versioned object.
    uid: Uuid,
    /// Its class, such as `PERSON`.
    kind: String,
}

impl std::fmt::Debug for PartyInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PartyInput")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// The parties of `inputs`.
///
/// # Errors
/// Fails validation with `directives` for a class that is no party.
fn parties(inputs: &[PartyInput]) -> laravel::Result<BTreeSet<Named>> {
    let mut parties = BTreeSet::new();
    for input in inputs {
        let Some(kind) = PartyKind::of_class(&input.kind) else {
            invalid!(directives => "party");
        };
        parties.insert(Named {
            uid: input.uid,
            kind,
        });
    }
    Ok(parties)
}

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
    kind: Option<String>,
    /// The effect of an added directive, `permit` or `deny`.
    #[serde(default)]
    effect: Option<String>,
    /// What an added directive covers: `record`, `documents`, `kinds`,
    /// `categories` or `sensitivities`.
    #[serde(default)]
    covers: Option<String>,
    /// The documents an added directive covers, by their versioned object.
    #[serde(default)]
    documents: BTreeSet<Uuid>,
    /// The templates an added directive covers.
    #[serde(default)]
    kinds: BTreeSet<String>,
    /// The categories of data an added directive covers, `{system}|{code}`.
    #[serde(default)]
    categories: BTreeSet<String>,
    /// The sensitivities an added directive covers, `{system}|{code}`.
    #[serde(default)]
    sensitivities: BTreeSet<String>,
    /// The first day the data an added directive covers were stored.
    #[serde(default)]
    stored_from: Option<Date>,
    /// The last day they were.
    #[serde(default)]
    stored_until: Option<Date>,
    /// The parties an added directive names.
    #[serde(default)]
    names: Vec<PartyInput>,
    /// The parties it leaves out.
    #[serde(default)]
    except: Vec<PartyInput>,
    /// The first day an added directive is in force.
    #[serde(default)]
    from: Option<Date>,
    /// The last day an added directive is in force.
    #[serde(default)]
    until: Option<Date>,
    /// `emergency_override`.
    #[serde(default)]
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
    /// The directives of the next version, in their order.
    #[serde(default)]
    directives: Vec<DirectiveInput>,
    /// Why the settings change, the version's audit description.
    // NOTE: ITS-REST 1.1.0 overview, "openehr-audit-details": the reason travels as a quoted
    // header value, which ends at a double quote and carries visible ASCII as text.
    #[validate(
        required.message("reason"),
        max_length(500).message("reasonLength"),
        regex(r"\A[ !#-~]*\z").message("reasonText")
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
        cdr.record(&credential, ehr_id),
        cdr.ehr_access(&credential, ehr_id),
        cdr.ehr_access_history(&credential, ehr_id),
    );
    let record = header(head)?;
    let names = names(&cdr, &credential, ehr_id, access.as_ref().ok()).await;
    Ok(inertia::render(
        "Record/Access",
        props! {
            ehrId => ehr_id,
            record => record,
            settings => Part::of("EHR access", read(access, &names), |settings| settings),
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
    let (head, access, documents, kinds, data) = futures::join!(
        cdr.record(&credential, ehr_id),
        cdr.ehr_access(&credential, ehr_id),
        cdr.named_compositions(&credential, ehr_id),
        kinds(&cdr, &credential, ehr_id),
        data_choices(&cdr, &credential, ehr_id),
    );
    let record = header(head)?;
    let names = names(&cdr, &credential, ehr_id, access.as_ref().ok()).await;
    Ok(inertia::render(
        "Record/AccessEdit",
        props! {
            ehrId => ehr_id,
            record => record,
            settings => Part::of("EHR access", read(access, &names), |settings| settings),
            documents => Part::of("compositions", documents, |list| list.iter().map(Choice::from).collect::<Vec<_>>()),
            kinds => Part::of("kinds of document", kinds, std::convert::identity),
            data => Part::of("categories of data", data, std::convert::identity),
            now => jiff::Timestamp::now().to_string(),
        },
    ))
}

/// The settings of `access` as the pages draw them, each party and document
/// they name by `names`; settings the view model cannot read are the CDR's
/// answer of an unexpected shape.
fn read(
    access: Result<EhrAccess, CdrError>,
    names: &BTreeMap<String, String>,
) -> Result<Settings, CdrError> {
    access.and_then(|access| Settings::of(&access, names).map_err(|_unread| CdrError::Shape))
}

/// The names of the parties and the documents `access` names, by their
/// versioned object, as far as the user may read them.
async fn names(
    cdr: &Cdr,
    credential: &Credential,
    ehr_id: Uuid,
    access: Option<&EhrAccess>,
) -> BTreeMap<String, String> {
    let Some(Ok(mentioned)) = access.map(named_objects) else {
        return BTreeMap::new();
    };
    let documents = async {
        if mentioned.documents.is_empty() {
            Ok(Vec::new())
        } else {
            cdr.named_compositions(credential, ehr_id).await
        }
    };
    let (parties, documents) =
        futures::join!(cdr.party_names(credential, &mentioned.parties), documents);
    // NOTE: our own design, a name only describes a directive, so one that does not read leaves
    // "a named party" or a count in its place and the directive is drawn.
    let mut names = unread("party names", parties).unwrap_or_default();
    names.extend(
        unread("compositions", documents)
            .unwrap_or_default()
            .into_iter()
            .map(|one| (one.vo_id.to_string(), one.name)),
    );
    names
}

/// What `read` answered, its failure logged once under `what`.
fn unread<T>(what: &'static str, read: Result<T, CdrError>) -> Option<T> {
    read.inspect_err(|error| {
        let failure = error.failure();
        tracing::warn!(read = what, kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
    })
    .ok()
}

/// The kinds of document the CDR stores, each with how many documents of the
/// record it covers now, those the record holds first.
async fn kinds(
    cdr: &Cdr,
    credential: &Credential,
    ehr_id: Uuid,
) -> Result<Vec<DocumentKind>, CdrError> {
    let (adl14, adl2, held) = futures::try_join!(
        cdr.templates(credential, Adl::Adl14),
        cdr.templates(credential, Adl::Adl2),
        cdr.record_kinds(credential, ehr_id),
    )?;
    Ok(DocumentKind::list(adl14.into_iter().chain(adl2), &held))
}

/// The categories and the sensitivities a directive on the record can cover,
/// each with how many of its documents it covers now.
async fn data_choices(
    cdr: &Cdr,
    credential: &Credential,
    ehr_id: Uuid,
) -> Result<DataChoices, CdrError> {
    let (categories, sensitivities) = futures::try_join!(
        cdr.data_categories(credential),
        cdr.data_sensitivities(credential),
    )?;
    let categories: Vec<(Term, bool)> = categories
        .into_iter()
        .map(|category| {
            let mapped = !category.stored_templates.is_empty();
            (category_term(category.system, category.code), mapped)
        })
        .collect();
    let sensitivities: Vec<Term> = sensitivities.into_iter().map(sensitivity_term).collect();
    let scopes = categories
        .iter()
        .map(|(term, _)| Covers::Categories(vec![term.clone()]))
        .chain(
            sensitivities
                .iter()
                .map(|term| Covers::Sensitivities(vec![term.clone()])),
        )
        .map(|covers| covers.scope().map_err(|_unwritable| CdrError::Shape))
        .collect::<Result<Vec<_>, CdrError>>()?;
    if scopes.is_empty() {
        return Ok(DataChoices::default());
    }
    let mut held = cdr
        .access_coverage(credential, ehr_id, &scopes)
        .await?
        .into_iter();
    // The CDR answers one count a scope, in the order asked: the categories, then the sensitivities.
    let mut choice = |term: Term, name: Option<String>, mapped: bool| {
        Some(DataChoice {
            id: term.code.to_string(),
            code: term.code.code,
            name,
            mapped,
            held: held.next()?,
        })
    };
    Ok(DataChoices {
        categories: categories
            .into_iter()
            .filter_map(|(term, mapped)| choice(term, None, mapped))
            .collect(),
        sensitivities: sensitivities
            .into_iter()
            .filter_map(|term| {
                let name = term.text.clone();
                choice(term, Some(name), true)
            })
            .collect(),
    })
}

/// The category `code` of the code system `system`; the CDR's map carries no
/// text, so its code stands for one.
fn category_term(system: String, code: String) -> Term {
    Term {
        text: code.clone(),
        code: DataCode { system, code },
    }
}

/// The sensitivity `code` under the `names` the access policy gives the data.
fn sensitivity_term((code, names): (DataCode, BTreeSet<String>)) -> Term {
    Term {
        code,
        text: names.into_iter().collect::<Vec<_>>().join(", "),
    }
}

/// `PUT /patients/{ehr_id}/access`: commits the posted directives as the
/// version after the one the form was drawn from.
///
/// # Errors
/// Fails validation with `version` when a newer version was saved since the
/// form was drawn, with `directives` for a directive the form cannot commit,
/// with `reason` for a reason no header carries, with `scheme` for settings
/// of another scheme, and with `cdr` for any other refusal or failure of the
/// CDR.
pub async fn update(
    cdr: Inject<Cdr>,
    site: Inject<Site>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
    Valid(input): Valid<AccessInput>,
) -> laravel::Result<Redirect> {
    let Ok(audit) = audit_details(MODIFICATION, input.reason.trim()) else {
        invalid!(reason => "reasonText");
    };
    let current = match cdr.ehr_access(&credential, ehr_id).await {
        Ok(current) => current,
        Err(error) => return version_refused(&error, SAVE_ACCESS),
    };
    let offered = chosen(&cdr, &credential, ehr_id, &input.directives).await?;
    let zone = TimeZone::get(&site.time_zone).unwrap_or(TimeZone::UTC);
    let access = edited(current, &input.directives, &offered, &zone)?;
    match cdr
        .update_ehr_access(&credential, ehr_id, &input.version, &access, &audit)
        .await
    {
        Ok(covering) => {
            let notice = match covering {
                Covering::Data => "accessSaved",
                Covering::NoneOfACategory => "accessSavedCoversNone",
            };
            Ok(Redirect::to(format!("/patients/{ehr_id}/access")).with(NOTICE, notice))
        }
        Err(error) => version_refused(&error, SAVE_ACCESS),
    }
}

/// The categories and sensitivities the CDR offers, by the id the form posts.
#[derive(Debug, Default)]
struct Offered {
    /// The categories of its map in force.
    categories: BTreeMap<String, Term>,
    /// The sensitivities its access policy classifies data by.
    sensitivities: BTreeMap<String, Term>,
}

/// The terms `ids` choose of `offered`.
///
/// # Errors
/// Fails validation with `directives` for one the CDR does not offer.
fn terms(ids: &BTreeSet<String>, offered: &BTreeMap<String, Term>) -> laravel::Result<Vec<Term>> {
    match ids.iter().map(|id| offered.get(id).cloned()).collect() {
        Some(terms) => Ok(terms),
        None => invalid!(directives => "gone"),
    }
}

/// `terms` by the id the form posts.
fn by_id(terms: impl Iterator<Item = Term>) -> BTreeMap<String, Term> {
    terms.map(|term| (term.code.to_string(), term)).collect()
}

/// Checks that the CDR holds every document and kind of document `rows`
/// choose, since a directive on any other would cover nothing, and answers
/// the categories and sensitivities it offers for the rows that choose one.
///
/// # Errors
/// Fails validation with `directives` for a choice the CDR does not hold,
/// and with `cdr` when it does not say.
async fn chosen(
    cdr: &Cdr,
    credential: &Credential,
    ehr_id: Uuid,
    rows: &[DirectiveInput],
) -> laravel::Result<Offered> {
    if rows.iter().any(|row| !row.documents.is_empty()) {
        let held: BTreeSet<Uuid> = match cdr.named_compositions(credential, ehr_id).await {
            Ok(held) => held.into_iter().map(|one| one.vo_id).collect(),
            Err(error) => return version_refused(&error, SAVE_ACCESS),
        };
        if rows.iter().any(|row| !row.documents.is_subset(&held)) {
            invalid!(directives => "gone");
        }
    }
    if rows.iter().any(|row| !row.kinds.is_empty()) {
        let stored = futures::try_join!(
            cdr.templates(credential, Adl::Adl14),
            cdr.templates(credential, Adl::Adl2),
        );
        let held: BTreeSet<String> = match stored {
            Ok((adl14, adl2)) => adl14
                .into_iter()
                .chain(adl2)
                .map(|one| one.template_id)
                .collect(),
            Err(error) => return version_refused(&error, SAVE_ACCESS),
        };
        if rows.iter().any(|row| !row.kinds.is_subset(&held)) {
            invalid!(directives => "gone");
        }
    }
    let mut offered = Offered::default();
    if rows.iter().any(|row| !row.categories.is_empty()) {
        offered.categories = match cdr.data_categories(credential).await {
            Ok(categories) => by_id(
                categories
                    .into_iter()
                    .map(|one| category_term(one.system, one.code)),
            ),
            Err(error) => return version_refused(&error, SAVE_ACCESS),
        };
    }
    if rows.iter().any(|row| !row.sensitivities.is_empty()) {
        offered.sensitivities = match cdr.data_sensitivities(credential).await {
            Ok(sensitivities) => by_id(sensitivities.into_iter().map(sensitivity_term)),
            Err(error) => return version_refused(&error, SAVE_ACCESS),
        };
    }
    Ok(offered)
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
    offered: &Offered,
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
    let mut kept = BTreeSet::new();
    let mut directives = Vec::with_capacity(rows.len());
    for row in rows {
        let name = row.name.trim();
        let directive = match row.kept {
            Some(position) => {
                let (Some(directive), true) = (stored.get(position), kept.insert(position)) else {
                    invalid!(directives => "kept");
                };
                let mut directive = directive.clone();
                if text_of(&directive.name).trim() != name {
                    directive.name = text(name);
                }
                directive.emergency_override = row.emergency;
                directive
            }
            None => added(row, name, &node, offered, zone)?,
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

/// The directive `row` adds, named `name`, at the archetype node `node`, its
/// days read in the site's time zone `zone`.
///
/// # Errors
/// Fails validation with `directives` for a kind, an effect or a coverage
/// outside the codes, and for a directive that cannot be written
/// ([`crate::cdr::access_directive::Unwritable`]).
fn added(
    row: &DirectiveInput,
    name: &str,
    node: &str,
    offered: &Offered,
    zone: &TimeZone,
) -> laravel::Result<AccessDirective> {
    let Some(kind) = row.kind.as_deref().and_then(Kind::of) else {
        invalid!(directives => "kind");
    };
    let denies = match row.effect.as_deref() {
        Some("deny") => true,
        Some("permit") => false,
        _ => invalid!(directives => "effect"),
    };
    let covers = match row.covers.as_deref() {
        None | Some("record") => Covers::Record,
        Some("documents") => Covers::Documents(row.documents.clone()),
        Some("kinds") => Covers::Kinds(row.kinds.clone()),
        Some("categories") => Covers::Categories(terms(&row.categories, &offered.categories)?),
        Some("sensitivities") => {
            Covers::Sensitivities(terms(&row.sensitivities, &offered.sensitivities)?)
        }
        Some(_) => invalid!(directives => "covers"),
    };
    let new = NewDirective {
        name,
        node,
        kind,
        denies,
        covers,
        stored: Days {
            from: row.stored_from,
            until: row.stored_until,
        },
        names: parties(&row.names)?,
        except: parties(&row.except)?,
        force: Days {
            from: row.from,
            until: row.until,
        },
        emergency: row.emergency,
    };
    match new.directive(zone) {
        Ok(directive) => Ok(directive),
        Err(unwritable) => invalid!(directives => unwritable.to_string()),
    }
}
