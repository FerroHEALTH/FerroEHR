// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The headers that tell a client what it is to know beside an answer: what a
//! commit or an import accepted without anyone checking it, and what holds of
//! the whole record an answer opens. No openEHR spec governs them: our own
//! design.

use axum::response::Response;
use ferroehr::ids::EhrId;
use ferroehr::service::admin::moved_away::MovedAway;
use ferroehr::service::response::ResourceMeta;
use ferroehr::storage::ehr_repo::RecordNotices;
use ferroehr::versioning::notice::{CommitNotices, ImportNotices};
use http::{HeaderValue, header};

/// The response header of what a client is to know beside the answer.
///
/// A commit counts in it what it accepted without anyone checking it,
/// `not-checked=2`, and an answer that opens a record says since when a fact of
/// the whole record holds, `archived=2026-12-20T08:30:00Z`. It names no path,
/// code, value or person, since a header ends up in proxy logs. No openEHR spec
/// governs it: our own design (#8189, #8421).
pub(crate) const H_NOTICES: &str = "ferroehr-notices";

/// The relation type of the link to a version's notices (RFC 8288 §2.1.2).
const NOTICES_RELATION: &str = "https://ferroehr.eu/rel/notices";

/// The relation type of the link to a directory's version before an import.
const FORMER_RELATION: &str = "https://ferroehr.eu/rel/former-directory";

/// Set the [`H_NOTICES`] header of the commit `meta` describes, with the doubt whose
/// the record is, and a `Link` to the notices of each COMPOSITION version that has any.
/// A commit with none sets neither.
pub(crate) fn set_notices(resp: &mut Response, extensions_path: &str, meta: &ResourceMeta) {
    let mut counted = CommitNotices::default().counts();
    for (_, notices) in &meta.noticed {
        for ((_, sum), (_, count)) in counted.iter_mut().zip(notices.counts()) {
            *sum += count;
        }
    }
    let mut told = counts(&counted);
    told.extend(in_doubt(meta.record_notices().in_doubt_since));
    tell(resp, told);
    for uid in meta.noticed.iter().filter_map(|(uid, _)| uid.as_ref()) {
        let link = format!(
            "<{extensions_path}/ehr/{}/composition/{uid}/notices>; rel=\"{NOTICES_RELATION}\"",
            meta.ehr_id
        );
        if let Ok(link) = HeaderValue::from_str(&link) {
            resp.headers_mut().append(header::LINK, link);
        }
    }
}

/// Set the [`H_NOTICES`] header of an import to what it counts over the
/// versions it stored, with the doubt whose the record is. The versions list their own notices. Our own design
/// (#8335).
pub(crate) fn set_import_notices(resp: &mut Response, notices: &ImportNotices) {
    let mut told = counts(&[
        ("template-missing", notices.template_missing),
        ("template-refused", notices.template_refused),
        ("not-checked", notices.not_checked),
        ("image-missing", notices.image_missing),
        ("references-dropped", notices.references_dropped),
        ("references-not-judged", notices.references_not_judged),
    ]);
    told.extend(in_doubt(notices.in_doubt_since));
    tell(resp, told);
}

/// Set the [`H_NOTICES`] header of the erasure of an EHR to the doubt about a record that
/// can hold documents of the same patient, and stays. Our own design (#8847).
pub(crate) fn set_erasure_notices(resp: &mut Response, in_doubt_since: Option<jiff::Timestamp>) {
    tell(resp, in_doubt(in_doubt_since).into_iter().collect());
}

/// Count in the [`H_NOTICES`] header of an expanded read the `missing` images of its
/// body the object store has lost; none sets no header. Our own design (#8826).
pub(crate) fn set_missing_images(resp: &mut Response, missing: usize) {
    tell(resp, counts(&[("image-missing", missing)]));
}

/// Link the version before the import of each `FOLDER` of `ehr_id` that lost a
/// reference the caller may read, by its `directory` address under `base_path`.
/// Our own design (#8603).
pub(crate) fn link_former_folders(
    resp: &mut Response,
    base_path: &str,
    ehr_id: EhrId,
    notices: &ImportNotices,
) {
    for uid in &notices.former_folders {
        let link = format!("<{base_path}/ehr/{ehr_id}/directory/{uid}>; rel=\"{FORMER_RELATION}\"");
        if let Ok(link) = HeaderValue::from_str(&link) {
            resp.headers_mut().append(header::LINK, link);
        }
    }
}

/// Each kind of `counted` with something to count.
fn counts(counted: &[(&str, usize)]) -> Vec<String> {
    counted
        .iter()
        .filter(|(_, count)| *count > 0)
        .map(|(kind, count)| format!("{kind}={count}"))
        .collect()
}

/// The doubt since `since`, as the day it began: the time would say more of the other
/// patient than the reader needs.
fn in_doubt(since: Option<jiff::Timestamp>) -> Option<String> {
    Some(since?.strftime("record-in-doubt=%Y-%m-%d").to_string())
}

/// Put `told` into the [`H_NOTICES`] header after what it says already; nothing to
/// tell sets no header.
fn tell(resp: &mut Response, told: Vec<String>) {
    let said = resp.headers().get(H_NOTICES).and_then(|v| v.to_str().ok());
    let told: Vec<String> = said.map(str::to_owned).into_iter().chain(told).collect();
    if !told.is_empty()
        && let Ok(value) = HeaderValue::from_str(&told.join(", "))
    {
        resp.headers_mut().insert(H_NOTICES, value);
    }
}

/// Set the [`H_NOTICES`] header of an answer that opens a record to what holds
/// of the whole of it, each since when: `archived`, `undone-merge` while nobody has
/// decided whose the documents written during a merge that is undone are, and
/// `record-in-doubt` while nobody knows whose some documents are.
/// None of them sets no header. Our own design (#8421, #8840).
pub(crate) fn set_record_notices(resp: &mut Response, notices: RecordNotices) {
    let told: Vec<String> = [
        ("archived", notices.archived_at),
        ("undone-merge", notices.undone_merge_since),
    ]
    .into_iter()
    .filter_map(|(kind, since)| Some(format!("{kind}={}", since?)))
    .chain(in_doubt(notices.in_doubt_since))
    .collect();
    tell(resp, told);
}

/// Set the [`H_NOTICES`] header of an act on a document that was moved to another record,
/// which does not reach its copy: `document-moved`, with the version it became for a caller
/// who may read the record that is in. Our own design (#8907).
pub(crate) fn set_document_moved(resp: &mut Response, moved: Option<&MovedAway>) {
    let told = moved.map(|moved| match &moved.version_uid {
        Some(version_uid) => format!("document-moved={version_uid}"),
        None => "document-moved".to_owned(),
    });
    tell(resp, told.into_iter().collect());
}

/// The header of a commit of access settings that names the directives covering
/// nothing now, by their place in the settings. No openEHR spec governs it:
/// our own design (#8158).
const H_COVERS_NOTHING: &str = "covers-nothing";

/// Set the [`H_COVERS_NOTHING`] header of the commit `meta` describes, as
/// `directives[0], directives[2]`; a commit with no such directive sets none.
pub(crate) fn set_covers_nothing(resp: &mut Response, meta: &ResourceMeta) {
    let named: Vec<String> = meta
        .uncovering
        .iter()
        .map(|at| format!("directives[{at}]"))
        .collect();
    if !named.is_empty()
        && let Ok(value) = HeaderValue::from_str(&named.join(", "))
    {
        resp.headers_mut().insert(H_COVERS_NOTHING, value);
    }
}
