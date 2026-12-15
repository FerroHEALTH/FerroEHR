// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The forms a COMPOSITION read rendered a version in, kept so a repeated
//! read of the version writes none of them again (#7696, #7701).
//!
//! A version never changes once committed (RM common master06 §Version
//! Identification), so the version and the form name the bytes: canonical JSON
//! inflated from the gzip member it is stored as, canonical XML in one lineage
//! (ITS-REST `Resources.md` §XML Format), or FLAT or STRUCTURED (ITS-REST
//! §Simplified Formats) flattened with one web template. An erasure
//! rewrites a version's stored body, so a rendering is served only when the
//! bytes the read found in the store are the bytes it was rendered from, and
//! only after the read was judged and logged as any read is. The renderings
//! live in the version copy (`version_copy`). No
//! openEHR spec governs the copy: our own design.

use std::sync::Arc;

use bytes::Bytes;
use openehr_its::xml::runtime::Namespace;
use openehr_sdt::flat::webtemplate::model::WebTemplate;

use crate::ids::VoId;
use crate::service::ehr::version_copy::{RenderKey, Rendering, VersionCopy};
use crate::storage::stored_text::StoredText;
use crate::versioning::object_version_id::TreeId;

/// A form a COMPOSITION version is served in other than the bytes it is
/// stored as.
#[derive(Debug, Clone, Copy)]
pub enum Form<'a> {
    /// Canonical JSON, the stored gzip member inflated.
    Json,
    /// Canonical XML in the lineage `Accept` named.
    Xml(Namespace),
    /// FLAT, flattened with the web template.
    Flat(&'a Arc<WebTemplate>),
    /// STRUCTURED, flattened with the web template.
    Structured(&'a Arc<WebTemplate>),
}

impl Form<'_> {
    /// The form's name in a rendering's key.
    fn name(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Xml(ns) => ns.uri(),
            Self::Flat(_) => "flat",
            Self::Structured(_) => "structured",
        }
    }
}

/// The place one read version's renderings are kept: the version and the
/// template it was committed against.
#[derive(Clone)]
pub struct RenderSlot {
    copy: Arc<VersionCopy>,
    vo_id: VoId,
    tree: TreeId,
    template_id: Option<String>,
}

impl std::fmt::Debug for RenderSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RenderSlot")
            .field("vo_id", &self.vo_id)
            .field("tree", &self.tree)
            .finish_non_exhaustive()
    }
}

impl RenderSlot {
    /// The slot of the version `tree` of `vo_id`, committed against
    /// `template_id`.
    pub(crate) fn new(
        copy: Arc<VersionCopy>,
        (vo_id, tree): (VoId, TreeId),
        template_id: Option<String>,
    ) -> Self {
        Self {
            copy,
            vo_id,
            tree,
            template_id,
        }
    }

    /// The template the version was committed against.
    #[must_use]
    pub fn template_id(&self) -> Option<&str> {
        self.template_id.as_deref()
    }

    /// The version as `form` rendered it from the stored bytes of `body`,
    /// when a read kept it, flattened with the same web template for a
    /// simplified form.
    pub async fn get(&self, form: Form<'_>, body: &StoredText) -> Option<Bytes> {
        let rendering = self.copy.rendering(&self.key(form)).await?;
        let same_template = match (template_of(form), &rendering.template) {
            (None, None) => true,
            (Some(current), Some(kept)) => std::ptr::eq(kept.as_ptr(), Arc::as_ptr(current)),
            _ => false,
        };
        (same_template && rendering.source == body.stored()).then_some(rendering.text)
    }

    /// Keep `text` as the version rendered in `form` from the stored bytes of
    /// `body`.
    pub async fn keep(&self, form: Form<'_>, body: &StoredText, text: Bytes) {
        let rendering = Rendering {
            text,
            source: Bytes::copy_from_slice(body.stored()),
            template: template_of(form).map(Arc::downgrade),
        };
        self.copy.keep_rendering(self.key(form), rendering).await;
    }

    /// The rendering's key.
    fn key(&self, form: Form<'_>) -> RenderKey {
        (self.vo_id, self.tree, form.name())
    }
}

/// The web template a simplified form is flattened with.
fn template_of(form: Form<'_>) -> Option<&Arc<WebTemplate>> {
    match form {
        Form::Json | Form::Xml(_) => None,
        Form::Flat(template) | Form::Structured(template) => Some(template),
    }
}
