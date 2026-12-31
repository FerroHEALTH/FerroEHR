// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The three resolvers of a change: each turns a [`super::Change`] arm into
//! the [`super::ResolvedWrite`] the commit stores, on the commit transaction.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): commit bodies are the canonical \
              form the commit interior carries (stored-content class)"
)]

use serde_json::Value;
use sqlx::PgConnection;

use super::precondition::Expected;
use super::{
    ResolvedWrite, next_version, reject_deleted_with_data, resolve_lifecycle, validate_transition,
    version_uid,
};
use crate::error::ServiceError;
use crate::ids::{AllocatedVoId, EhrId, VoId};
use crate::storage::render::index::Rendered;
use crate::storage::version_repo::stated::Stated;
use crate::telemetry::stage::{self, Stage};
use crate::versioning::body::Body;
use crate::versioning::coded::LIFECYCLE_STATE;
use crate::versioning::notice::Notice;
use crate::versioning::object_version_id::{TreeId, object_version_id, uid_names_object};
use crate::versioning::{
    Kind, SigningCtx, attestation, committer, external, lifecycle, person, profile, system,
};

/// A logically deleted version of `vo_id` after the open tip `expected` names.
#[expect(
    clippy::too_many_arguments,
    reason = "the fields of `Change::Delete` as it is destructured; a struct \
              for them would repeat the enum variant"
)]
pub(super) async fn resolve_delete(
    tx: &mut PgConnection,
    ctx: &SigningCtx<'_>,
    at: Placing,
    vo_id: VoId,
    kind: Kind,
    expected: Option<Expected>,
    (signature, lifecycle_text): (Option<String>, Option<Stated>),
    attestations: Vec<attestation::AttestationInput>,
    other_input_version_uids: Vec<String>,
) -> Result<ResolvedWrite, ServiceError> {
    let next = next_version(
        tx,
        at.ehr_id,
        vo_id,
        kind,
        expected.as_ref(),
        &ctx.system_id,
        at.preplaced,
    )
    .await?;
    person::refuse_altering_others(tx, kind, vo_id, &next.preceding).await?;
    system::admit_delete(tx, kind, vo_id, &next.preceding).await?;
    external::admit_delete(tx, kind, vo_id).await?;
    lifecycle::refuse_already_deleted(kind, vo_id, &next.preceding_lifecycle)?;
    // A deleted version carries no data — its `ORIGINAL_VERSION.data` is
    // Void (master06 §Logical Deletion); the signature is over the
    // data-less version wrapper.
    Ok(ResolvedWrite {
        kind,
        vo_id,
        ehr_id: at.ehr_id,
        ordinal: next.ordinal,
        tree: next.tree,
        lifecycle: lifecycle::state::DELETED.to_owned(),
        lifecycle_text: lifecycle_text
            .and_then(|text| LIFECYCLE_STATE.kept(lifecycle::state::DELETED, text)),
        preceding_uid: Some(next.preceding_uid),
        other_input_version_uids,
        template_id: None,
        client_signature: signature,
        body: None,
        rendered: None,
        content_digest: None,
        party_facts: None,
        keeps_access: false,
        party_refs: Vec::new(),
        shared_from: None,
        preceding: None,
        // A deleted version's data is Void (master06 §Logical
        // Deletion): there is no body a generation could fail to
        // express.
        stable_compatible: true,
        origins: Vec::new(),
        episodes: Vec::new(),
        attestations,
        notices: Vec::new(),
        is_first_folder: false,
        time_committed: at.known_now.unwrap_or(next.now),
    })
}

/// Where a write lands: its EHR, the commit instant the caller read and the
/// placement it already holds.
pub(super) struct Placing {
    pub(super) ehr_id: Option<EhrId>,
    pub(super) known_now: Option<jiff::Timestamp>,
    pub(super) preplaced: super::Placed,
}

/// The content half of a create or a modify, as the change carries it.
pub(super) struct Content {
    pub(super) allocated: Option<AllocatedVoId>,
    pub(super) kind: Kind,
    pub(super) body: Body,
    pub(super) lifecycle_state: Option<String>,
    pub(super) lifecycle_text: Option<Stated>,
    pub(super) template_id: Option<String>,
    pub(super) signature: Option<String>,
    pub(super) attestations: Vec<attestation::AttestationInput>,
    pub(super) notices: Vec<Notice>,
    pub(super) other_input_version_uids: Vec<String>,
}

/// A body ready to store: the body itself, its canonical text, its
/// `stable_compatible` stamp and its origins.
struct Prepared {
    /// The sealed, uid-stamped body.
    body: Body,
    /// Its one rendering: the `version.body` text and the index the node rows
    /// are read off.
    rendered: Rendered,
    stable_compatible: bool,
    origins: Vec<String>,
    /// The episodes a COMPOSITION is placed in.
    episodes: Vec<crate::versioning::episode::EpisodeKey>,
    /// SHA-256 over the canonical body with the root `uid` removed
    /// ([`crate::storage::render::content_digest`]).
    content_digest: [u8; 32],
    /// What a party body holds that the binding hooks read, derived before
    /// the body is decomposed (#5220); `None` for every other kind.
    party_facts: Option<Box<crate::party_binding::derive::Facts>>,
    /// The party references the body carries, judged after the commit's
    /// inserts ([`crate::versioning::party_refs`]).
    party_refs: Vec<crate::versioning::party_refs::Reference>,
}

/// Where a create or a modify places its prepared body, and the envelope it
/// commits it under.
struct Placed {
    kind: Kind,
    vo_id: VoId,
    ehr_id: Option<EhrId>,
    ordinal: i32,
    tree: TreeId,
    lifecycle: (String, Option<Stated>),
    preceding_uid: Option<String>,
    shared_from: Option<i32>,
    preceding: Option<Box<super::Preceding>>,
    is_first_folder: bool,
    time_committed: jiff::Timestamp,
    envelope: Committal,
}

/// What a content carries beside its body and lifecycle state.
struct Committal {
    other_input_version_uids: Vec<String>,
    template_id: Option<String>,
    client_signature: Option<String>,
    attestations: Vec<attestation::AttestationInput>,
    notices: Vec<Notice>,
}

impl Prepared {
    /// The write that stores this body where `placed` puts it.
    fn written(self, placed: Placed) -> ResolvedWrite {
        let Committal {
            other_input_version_uids,
            template_id,
            client_signature,
            attestations,
            notices,
        } = placed.envelope;
        ResolvedWrite {
            kind: placed.kind,
            vo_id: placed.vo_id,
            ehr_id: placed.ehr_id,
            ordinal: placed.ordinal,
            tree: placed.tree,
            lifecycle: placed.lifecycle.0,
            lifecycle_text: placed.lifecycle.1,
            preceding_uid: placed.preceding_uid,
            other_input_version_uids,
            template_id,
            client_signature,
            body: Some(self.body),
            rendered: Some(self.rendered),
            content_digest: Some(self.content_digest),
            party_facts: self.party_facts,
            keeps_access: false,
            party_refs: self.party_refs,
            shared_from: placed.shared_from,
            preceding: placed.preceding,
            stable_compatible: self.stable_compatible,
            origins: self.origins,
            episodes: self.episodes,
            attestations,
            notices,
            is_first_folder: placed.is_first_folder,
            time_committed: placed.time_committed,
        }
    }
}

/// The body bytes a point read serves verbatim (`version.body`) and their
/// content digest ([`crate::storage::render::content_digest`]), from one
/// rendering of the canonical value `canonical`.
///
/// # Errors
/// [`ServiceError`] when the value cannot serialize (a non-finite number,
/// unreachable for a codec-produced canonical value, refused loudly anyway).
pub(crate) fn canonical_text_and_digest(
    canonical: &Value,
) -> Result<(String, [u8; 32]), ServiceError> {
    let rendered = Body::render_canonical(canonical)?;
    let digest = crate::storage::render::content_digest(&rendered);
    Ok((rendered.into_text(), digest))
}

/// The lifecycle state a content write commits and the text kept beside it, with the deleted state refused,
/// because deleting the data and setting the state are one act (master06
/// §Logical Deletion). The body must arrive with its large inline
/// `DV_MULTIMEDIA` already externalized (`FerroEhrService::externalize`, run
/// before the transaction opens), so the stored, served and signed form is the
/// offloaded one and no upload waits under the transaction.
fn content_lifecycle(
    ctx: &SigningCtx<'_>,
    body: &Body,
    (stated, text): (Option<String>, Option<Stated>),
) -> Result<(String, Option<Stated>), ServiceError> {
    #[cfg(feature = "multimedia")]
    if let Some(engine) = ctx.multimedia {
        match body {
            Body::Canonical(canonical) => engine.ensure_externalized(canonical),
            typed => match typed.as_rm() {
                Some(rm) => engine.ensure_externalized_typed(rm),
                None => Ok(()),
            },
        }
        .map_err(|e| ServiceError::internal("externalize multimedia", e))?;
    }
    #[cfg(not(feature = "multimedia"))]
    let _ = (ctx, body);
    let lifecycle = resolve_lifecycle(stated)?;
    reject_deleted_with_data(&lifecycle)?;
    let text = text.and_then(|text| LIFECYCLE_STATE.kept(&lifecycle, text));
    Ok((lifecycle, text))
}

/// Stamp the version uid of the ACCEPTED body: the node rows the write
/// decomposes it into reassemble to these bytes, and the released-generation
/// reader's answer is what a later `stable` deployment reads back.
///
/// # Errors
/// The refusal of [`profile::stamp`], and a body that does not serialize or
/// names a malformed episode.
fn prepare_body(
    ctx: &SigningCtx<'_>,
    kind: Kind,
    vo_id: VoId,
    tree: TreeId,
    mut body: Body,
) -> Result<Prepared, ServiceError> {
    profile::refuse_empty_lists(ctx.spec_profile, &body)?;
    body.stamp_uid(&version_uid(&object_version_id(
        vo_id,
        &ctx.system_id,
        tree,
    ))?);
    let stable_compatible = {
        let _stage = stage::enter(Stage::Facts);
        profile::stamp(ctx.spec_profile, kind, &body)?
    };
    let rendered = body.render()?;
    let _stage = stage::enter(Stage::Facts);
    let origins = ctx
        .direct_origin
        .stamp_fed(crate::storage::render::fed_origins(&rendered))?;
    let content_digest = crate::storage::render::content_digest(&rendered);
    // NOTE: the party hooks read the one rendering of the body, whichever
    // form it was committed as (#6003).
    let read = crate::versioning::tree::Indexed::root(&rendered);
    let episodes = if kind == Kind::Composition {
        crate::versioning::episode::placed(read)?
    } else {
        Vec::new()
    };
    let party_facts = kind.is_demographic().then(|| {
        Box::new(crate::party_binding::derive::Facts::of(
            kind,
            read,
            ctx.binding,
        ))
    });
    let party_refs = crate::versioning::party_refs::of_body(kind, read);
    Ok(Prepared {
        body,
        rendered,
        stable_compatible,
        origins,
        episodes,
        content_digest,
        party_facts,
        party_refs,
    })
}

/// The first version of a new object.
pub(super) async fn resolve_create(
    tx: &mut PgConnection,
    ctx: &SigningCtx<'_>,
    at: Placing,
    mut content: Content,
) -> Result<ResolvedWrite, ServiceError> {
    let stated = (
        content.lifecycle_state.take(),
        content.lifecycle_text.take(),
    );
    let lifecycle = content_lifecycle(ctx, &content.body, stated)?;
    // a first version can only be `complete`/`incomplete`.
    validate_transition(None, &lifecycle.0)?;
    person::refuse_composing_for_others(content.kind, &content.body)?;
    if let committer::composer::Settled::UnlessUnchanged(_) =
        committer::composer::settle(content.kind, &mut content.body)?
    {
        return Err(ServiceError::not_permitted(committer::composer::REFUSAL));
    }
    let told = system::admit_content(tx, (content.kind, at.ehr_id), &content.body, None).await?;
    content.notices.extend(told);
    external::admit_content(content.kind, &content.body, content.template_id.as_deref())?;
    let vo_id = content
        .allocated
        .take()
        .map_or_else(|| VoId::minted(ctx.stamp), |allocated| allocated.id());
    let tree = TreeId::trunk(1);
    let body = prepare_body(ctx, content.kind, vo_id, tree, content.body)?;
    let time_committed = match at.known_now {
        Some(ts) => ts,
        None => crate::storage::version_repo::placement::tx_now(tx).await?,
    };
    Ok(body.written(Placed {
        kind: content.kind,
        vo_id,
        ehr_id: at.ehr_id,
        ordinal: 1,
        tree,
        lifecycle,
        preceding_uid: None,
        shared_from: None,
        preceding: None,
        is_first_folder: content.kind == Kind::Folder && at.ehr_id.is_some(),
        time_committed,
        envelope: Committal {
            other_input_version_uids: content.other_input_version_uids,
            template_id: content.template_id,
            client_signature: content.signature,
            attestations: content.attestations,
            notices: content.notices,
        },
    }))
}

/// A new version of `vo_id` after the open tip `expected` names.
pub(super) async fn resolve_modify(
    tx: &mut PgConnection,
    ctx: &SigningCtx<'_>,
    at: Placing,
    vo_id: VoId,
    expected: Option<Expected>,
    mut content: Content,
) -> Result<ResolvedWrite, ServiceError> {
    let kind = content.kind;
    // A party is held to it by its own rules, which read its relationships after.
    if kind == Kind::Composition
        && let Some(uid) = content.body.composition_uid()
    {
        uid_names_object(kind.as_str(), uid, vo_id)?;
    }
    let stated = (
        content.lifecycle_state.take(),
        content.lifecycle_text.take(),
    );
    let lifecycle = content_lifecycle(ctx, &content.body, stated)?;
    // A direct update is judged on its gate read before it gets here.
    let judged = kind == Kind::Composition && matches!(at.preplaced, super::Placed::Locked);
    let next = next_version(
        tx,
        at.ehr_id,
        vo_id,
        kind,
        expected.as_ref(),
        &ctx.system_id,
        at.preplaced,
    )
    .await?;
    if judged {
        crate::validation::versioned::check_versioned_composition_invariants(
            tx,
            vo_id,
            &content.body,
        )
        .await?;
    }
    person::refuse_composing_for_others(kind, &content.body)?;
    if let committer::composer::Settled::UnlessUnchanged(stated) =
        committer::composer::settle(kind, &mut content.body)?
    {
        committer::composer::confirm_unchanged(tx, vo_id, &next.preceding, &stated).await?;
    }
    let told = system::admit_content(
        tx,
        (kind, at.ehr_id),
        &content.body,
        Some((vo_id, &next.preceding)),
    )
    .await?;
    content.notices.extend(told);
    external::admit_content(kind, &content.body, content.template_id.as_deref())?;
    person::refuse_altering_others(tx, kind, vo_id, &next.preceding).await?;
    // NOTE: RM common master06 §Version Lifecycle: each transition is legal; the lost server
    // judged those a replay stands in for, whose versions between are gone (#8361).
    if !crate::party_binding::protect::rekey::restores(vo_id.0) {
        validate_transition(Some(&next.preceding_lifecycle), &lifecycle.0)?;
    }
    let body = prepare_body(ctx, kind, vo_id, next.tree, content.body)?;
    // Content equal to the preceding tip's is stored once: the new version
    // reads the tip's rows (its own, or the ones it shares), and nothing of
    // the commit's own record is skipped (#4415).
    let shared_from = (next.preceding.content_digest.as_deref() == Some(&body.content_digest[..]))
        .then_some(next.preceding.content_key);
    Ok(body.written(Placed {
        kind,
        vo_id,
        ehr_id: at.ehr_id,
        ordinal: next.ordinal,
        tree: next.tree,
        lifecycle,
        preceding_uid: Some(next.preceding_uid),
        shared_from,
        preceding: Some(next.preceding),
        is_first_folder: false,
        time_committed: at.known_now.unwrap_or(next.now),
        envelope: Committal {
            other_input_version_uids: content.other_input_version_uids,
            template_id: content.template_id,
            client_signature: content.signature,
            attestations: content.attestations,
            notices: content.notices,
        },
    }))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::canonical_text_and_digest;

    /// The digest written in two passes: the compact text with the root `uid`
    /// taken out.
    fn two_pass(canonical: &serde_json::Value) -> (String, [u8; 32]) {
        use sha2::Digest as _;
        let mut without = canonical.clone();
        if let Some(map) = without.as_object_mut() {
            map.shift_remove("uid");
        }
        let digested = serde_json::to_string(&without).unwrap();
        (
            serde_json::to_string(canonical).unwrap(),
            sha2::Sha256::digest(digested.as_bytes()).into(),
        )
    }

    #[test]
    fn one_pass_writes_the_text_and_digest_two_passes_wrote() {
        let uid = json!({ "_type": "OBJECT_VERSION_ID", "value": "a::b::1" });
        for canonical in [
            json!({ "_type": "COMPOSITION", "uid": uid, "name": { "value": "\"ä\"" } }),
            json!({ "uid": uid, "_type": "COMPOSITION", "language": 1.5 }),
            json!({ "_type": "COMPOSITION", "name": "n", "uid": uid }),
            json!({ "_type": "COMPOSITION" }),
            json!({ "uid": uid }),
            json!({}),
            json!(null),
        ] {
            assert_eq!(
                canonical_text_and_digest(&canonical).unwrap(),
                two_pass(&canonical),
                "{canonical}"
            );
        }
    }
}
