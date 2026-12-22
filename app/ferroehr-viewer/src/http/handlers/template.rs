// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A template's page, its files and its deletion.
//!
//! `GET /templates/{template_id}` draws its tree, `…/web` its web template
//! and `…/source` its source; `…/download` and `…/example` serve its source
//! and an example composition as files; `DELETE /templates/{template_id}`
//! deletes it.
//!
//! A template id is no patient data, so it travels in the path.

use axum::extract::{Path, Query};
use futures::future::try_join;
use http::StatusCode;
use http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;
use serde::Deserialize;

use crate::cdr::dashboard::TemplateKind;
use crate::cdr::template::SourceFormat;
use crate::cdr::{Cdr, CdrError, Credential};
use crate::http::handlers::templates::counted;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::part::Part;
use crate::views::template::{Node, Source, Tab, TemplatePage, WebFacts, nodes};
use crate::views::templates::{Adl, Held, Row};
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/templates/{template_id}", show);
    route.delete("/templates/{template_id}", delete);
    route.get("/templates/{template_id}/download", download);
    route.get("/templates/{template_id}/example", example);
    route.get("/templates/{template_id}/{view}", show);
}

/// The source format a `GET` of the Source tab asks for.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SourceQuery {
    /// `opt` or `adl2`; an ADL 1.4 template shows its OPT and an ADL 2
    /// template its ADL 2 source when it is absent.
    pub format: Option<String>,
}

/// The Definition API's kind of a template of `adl`.
fn kind(adl: Adl) -> TemplateKind {
    match adl {
        Adl::Adl14 => TemplateKind::Adl14,
        Adl::Adl2 => TemplateKind::Adl2,
    }
}

/// The template `template_id` among both lists of the CDR: `Ok(None)` when
/// neither holds it.
pub(crate) async fn held(
    cdr: &Cdr,
    credential: &Credential,
    template_id: &str,
) -> Result<Option<Held>, CdrError> {
    let (adl14, adl2) = try_join(
        cdr.templates(credential, TemplateKind::Adl14),
        cdr.templates(credential, TemplateKind::Adl2),
    )
    .await?;
    Ok(Held::of(adl14, adl2)
        .into_iter()
        .find(|template| template.id == template_id))
}

/// What a tab shows below the header.
#[derive(Default)]
struct Body {
    /// The nodes, on the Tree and Web template tabs.
    nodes: Option<Part<Vec<Node>>>,
    /// The web template's facts, on the Web template tab.
    web: Option<WebFacts>,
    /// The source, on its tab.
    source: Option<Part<Source>>,
}

/// `GET /templates/{template_id}` draws the template's tree, `…/web` its web
/// template and `…/source?format=…` its source, below its header.
///
/// # Errors
/// Fails with a `404` for any other view and when the CDR holds no such
/// template.
pub async fn show(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(segments): Path<Vec<String>>,
    Query(query): Query<SourceQuery>,
) -> laravel::Result<Page> {
    let (template_id, tab) = match segments.as_slice() {
        [template_id] => (template_id.clone(), Tab::Tree),
        [template_id, view] if view == "web" => (template_id.clone(), Tab::Web),
        [template_id, view] if view == "source" => (template_id.clone(), Tab::Source),
        _ => laravel::abort!(404),
    };
    let format = query.format.as_deref();
    let (cdr, credential) = (&*cdr, &credential);
    let template = match held(cdr, credential, &template_id).await {
        Ok(Some(template)) => template,
        Ok(None) => laravel::abort!(404),
        Err(error) => {
            return Ok(render(TemplatePage {
                tab,
                id: template_id,
                header: Part::of("template lists", Err(error), |row: Row| row),
                nodes: None,
                web: None,
                source: None,
            }));
        }
    };
    let adl = template.adl;
    let (header, body) = futures::future::join(
        counted(cdr, credential, template),
        body(cdr, credential, &template_id, adl, tab, format),
    )
    .await;
    Ok(render(TemplatePage {
        tab,
        id: template_id,
        header: Part::Read { value: header },
        nodes: body.nodes,
        web: body.web,
        source: body.source,
    }))
}

/// What `tab` shows of the template `template_id` of `adl`.
async fn body(
    cdr: &Cdr,
    credential: &Credential,
    template_id: &str,
    adl: Adl,
    tab: Tab,
    format: Option<&str>,
) -> Body {
    match tab {
        Tab::Source => {
            let format = match (adl, format) {
                (Adl::Adl14, Some("adl2")) | (Adl::Adl2, _) => SourceFormat::Adl2,
                (Adl::Adl14, _) => SourceFormat::Opt,
            };
            let name = match format {
                SourceFormat::Opt => "opt",
                SourceFormat::Adl2 => "adl2",
            };
            let read = cdr
                .template_source(credential, kind(adl), template_id, format)
                .await;
            Body {
                source: Some(Part::of("template source", read, |text| {
                    Source::of(name, text)
                })),
                ..Body::default()
            }
        }
        Tab::Tree | Tab::Web if adl == Adl::Adl14 => {
            let read = cdr.web_template_document(credential, template_id).await;
            let web = match (&read, tab) {
                (Ok(template), Tab::Web) => Some(WebFacts::of(template)),
                _ => None,
            };
            Body {
                nodes: Some(Part::of("web template", read, |template| nodes(&template))),
                web,
                source: None,
            }
        }
        Tab::Tree | Tab::Web => Body::default(),
    }
}

/// The rendered template page.
fn render(template: TemplatePage) -> Page {
    inertia::render("Template", props! { template => template })
}

/// The release of the template `template_id`, whose file or deletion is
/// asked for.
///
/// # Errors
/// Fails with a `404` when the CDR holds no such template, and a `502` when
/// it does not answer its lists.
async fn release(cdr: &Cdr, credential: &Credential, template_id: &str) -> laravel::Result<Adl> {
    match held(cdr, credential, template_id).await {
        Ok(Some(template)) => Ok(template.adl),
        Ok(None) => laravel::abort!(404),
        Err(error) => unread("template lists", &error),
    }
}

/// The `502` of a file whose read `error` failed.
fn unread<T>(read: &'static str, error: &CdrError) -> laravel::Result<T> {
    let failure = error.failure();
    tracing::warn!(read, kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
    laravel::abort!(502);
}

/// `text` as a file of `media`, named after the template `template_id`
/// with `ending`.
fn file(template_id: &str, ending: &str, media: &'static str, text: String) -> Response {
    let name: String = template_id
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_') {
                character
            } else {
                '_'
            }
        })
        .collect();
    (
        StatusCode::OK,
        [
            (CONTENT_TYPE, media.to_owned()),
            (
                CONTENT_DISPOSITION,
                format!("attachment; filename=\"{name}.{ending}\""),
            ),
        ],
        text,
    )
        .into_response()
}

/// `GET /templates/{template_id}/download`: an ADL 1.4 template's OPT, or an
/// ADL 2 template's source, as a file.
///
/// # Errors
/// Fails with a `404` when the CDR holds no such template, and a `502` when
/// it does not answer the source.
pub async fn download(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(template_id): Path<String>,
) -> laravel::Result<Response> {
    let adl = release(&cdr, &credential, &template_id).await?;
    let (format, media, ending) = match adl {
        Adl::Adl14 => (SourceFormat::Opt, "application/xml", "opt"),
        Adl::Adl2 => (SourceFormat::Adl2, "text/plain; charset=utf-8", "adl"),
    };
    match cdr
        .template_source(&credential, kind(adl), &template_id, format)
        .await
    {
        Ok(text) => Ok(file(&template_id, ending, media, text)),
        Err(error) => unread("template source", &error),
    }
}

/// `GET /templates/{template_id}/example`: an example composition of the
/// template, generated by the CDR, as a canonical JSON file.
///
/// # Errors
/// Fails with a `404` when the CDR holds no such template, and a `502` when
/// it does not answer the example.
pub async fn example(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(template_id): Path<String>,
) -> laravel::Result<Response> {
    let adl = release(&cdr, &credential, &template_id).await?;
    match cdr
        .template_example(&credential, kind(adl), &template_id)
        .await
    {
        Ok(text) => Ok(file(&template_id, "example.json", "application/json", text)),
        Err(error) => unread("template example", &error),
    }
}

/// `DELETE /templates/{template_id}`: deletes the template and goes to the
/// list.
///
/// # Errors
/// Fails validation with `cdr`, the failure's code, when the CDR refuses or
/// fails the delete.
pub async fn delete(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(template_id): Path<String>,
) -> laravel::Result<Redirect> {
    match cdr.delete_template(&credential, &template_id).await {
        Ok(()) => Ok(Redirect::to("/templates").with(NOTICE, "templateDeleted")),
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(write = "delete a template", kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
            invalid!(cdr => failure.to_string());
        }
    }
}
