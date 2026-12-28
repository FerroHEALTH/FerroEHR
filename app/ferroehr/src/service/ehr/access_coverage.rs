// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which directives about to be written cover nothing in a record now
//! (#8158).
//!
//! A directive may name a category of data, which the evaluator reads through
//! the deployment's category map. A category the map puts none of the
//! deployment's templates in hides nothing, and the person who asked for the
//! restriction (Regulation (EU) 2025/327, EHDS, Art. 8) has to be told.
//!
//! The check runs the evaluator's own predicate ([`Scopes::data`]) over the
//! record's compositions, so it is what a restriction with that scope refuses.
//! It is told to a reader of the record's settings alone, and leaves out what
//! that reader is not told of otherwise: a composition the EHDS Art. 3(3)
//! delay withholds from the person, and, for a gate-keeper, one a rule outside
//! the settings refuses them. No openEHR spec governs this: our own design.

use openehr_rm::draft::access_control::access_control::access_data_scope::AccessDataScope;
use openehr_rm::draft::access_control::access_control::access_directive_settings::AccessDirectiveSettings;
use openehr_rm::draft::access_control::terminology::Refusal;

use crate::access_eval::procedure::Outcome;
use crate::access_eval::scope::{CategoryIndex, Polarity, Scopes};
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::service::ehr::access_settings::EhrAccessSettings;
use crate::service::ehr::access_view::SettingsView;
use crate::storage::access_facts::{self, HeadFacts};
use crate::versioning::Kind;
use crate::versioning::audit::AuditInput;
use crate::versioning::body::Body;
use crate::versioning::change::Change;

impl FerroEhrService {
    /// The positions of the directives of an `EHR_ACCESS` among `changes`, about
    /// to be written to `ehr_id`, that name a category and cover no composition
    /// now.
    ///
    /// Nothing for a caller who does not read the settings in
    /// force, whom the write refuses.
    ///
    /// # Errors
    /// [`ServiceError`] when the store cannot be read.
    pub(in crate::service) async fn directives_covering_nothing(
        &self,
        ehr_id: EhrId,
        changes: &[(AuditInput, Change)],
    ) -> Result<Vec<usize>, ServiceError> {
        // NOTE: our own design, settings that do not read cover nothing here; the write refuses them.
        let Some(settings) = changes
            .iter()
            .find_map(|(_, change)| written_settings(change))
        else {
            return Ok(Vec::new());
        };
        let by_category: Vec<(usize, &[AccessDataScope])> = settings
            .directives
            .as_deref()
            .unwrap_or_default()
            .iter()
            .enumerate()
            .filter_map(|(at, directive)| Some((at, directive.data.as_deref()?)))
            .filter(|(_, data)| data.iter().any(|scope| scope.categories.is_some()))
            .collect();
        if by_category.is_empty() {
            return Ok(Vec::new());
        }
        let view = Box::pin(self.ehr_access_view(ehr_id)).await?;
        if !view.reads() {
            return Ok(Vec::new());
        }
        let written = EhrAccessSettings::Directives(Box::new(settings.clone()));
        let read = self.scopes_of(Some(&written));
        let held = self.countable(ehr_id, view).await?;
        Ok(by_category
            .into_iter()
            .filter(|(_, data)| {
                let pred = read.data(data, Polarity::Deny, None);
                !held.iter().any(|facts| pred.holds(&facts.item()))
            })
            .map(|(at, _)| at)
            .collect())
    }

    /// The data facts directives on an EHR with `settings` are read against,
    /// as the evaluator reads them for that EHR.
    fn scopes_of(&self, settings: Option<&EhrAccessSettings>) -> Scopes {
        let policy = self.access_policy().in_force();
        Scopes::of_settings(
            CategoryIndex::new(self.policy_registers().categories()),
            settings,
            policy
                .policy
                .as_deref()
                .and_then(|policy| policy.classifications.as_deref())
                .unwrap_or_default(),
        )
    }

    /// The compositions of `ehr_id` a reader of its settings as `view` is told
    /// a count of.
    async fn countable(
        &self,
        ehr_id: EhrId,
        view: SettingsView,
    ) -> Result<Vec<HeadFacts>, ServiceError> {
        // NOTE: EHDS Art. 3(3), data a professional has not released read as absent to the person,
        // so no count tells them that some wait.
        let delayed = crate::system_log::access_context::access_delay_enforced_on(ehr_id);
        let mut conn = crate::db::acquire::acquire(&self.pool).await?;
        let mut held = access_facts::compositions_of(&mut conn, ehr_id, delayed).await?;
        drop(conn);
        if view.redacts()
            && let Some(access) = crate::access_eval::condition::current()
        {
            let verdict = self.ehr_verdict(&access, ehr_id).await?;
            held.retain(|facts| told_of(verdict.outcome(&facts.item())));
        }
        Ok(held)
    }
}

/// Whether a gate-keeper is told of a composition the evaluator answers them
/// with `outcome`.
///
/// They are told of one they may read and of one a directive of the settings
/// they read keeps from them. A refusal that rests on anything else, such as the
/// controller's marking, which they are not shown, leaves it out.
const fn told_of(outcome: Outcome) -> bool {
    // NOTE: our own design (#8158), the first rule that refuses decides, so a composition both a
    // directive and the marking keep from the gate-keeper counts, as they read that directive.
    match outcome {
        Outcome::Admit => true,
        Outcome::Absent(code) | Outcome::Refused(code) => matches!(
            code,
            Refusal::Restricted
                | Refusal::OptOut
                | Refusal::ConsentDenied
                | Refusal::ConsentRequired
        ),
    }
}

/// The access directive settings of the `EHR_ACCESS` version `change` writes;
/// `None` for any other change and for settings that do not read.
fn written_settings(change: &Change) -> Option<AccessDirectiveSettings> {
    let (Change::Create { kind, body, .. } | Change::Modify { kind, body, .. }) = change else {
        return None;
    };
    let settings = match body {
        Body::EhrAccess(access) => serde_json::to_value(access.settings.as_ref()?).ok()?,
        Body::Canonical(draft) if *kind == Kind::EhrAccess => draft.get("settings")?.clone(),
        _ => return None,
    };
    serde_json::from_value(settings).ok()
}
