// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The check of an import's compositions against their templates, run beside
//! the import (#8335).
//!
//! An import stores what the source committed and refuses none of it for its
//! template (RM common `master06-change_control_package.adoc` §The Copy
//! Operation), so nothing waits for the check but the notices it finds. It
//! starts before the import's transaction, runs on the CPU pool while the
//! versions are stored, and its notices are written in that same transaction
//! just before it commits.
//!
//! It asks no terminology server: the transaction would hold its connection and
//! its locks while a server is slow or gone. A code whose value set only that
//! server knows is noted as not checked. No openEHR spec governs any of it: our
//! own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 3): EHR-Extract/dump-load compose over \
              verbatim stored content (RM common master06 §Copying)"
)]

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use futures::StreamExt;
use openehr_base::validate::InvariantViolation;
use openehr_sdt::flat::validation;
use openehr_sdt::flat::webtemplate::model::WebTemplate;
use serde_json::Value;
use sqlx::PgConnection;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::config::profile::SpecProfile;
use crate::cpu_pool::{self, CpuPoolError};
use crate::error::ServiceError;
use crate::ids::VoId;
use crate::service::FerroEhrService;
use crate::service::ehr::validation::{canonical_composition_messages, later_than_profile};
use crate::versioning::Kind;
use crate::versioning::import::{ImportContainer, ImportVersion};
use crate::versioning::lifecycle::state;
use crate::versioning::notice::{ImportNotices, Notice, NoticedVersion, Unchecked, Violation};
use crate::versioning::stated::stated_template;

/// How many compositions the imports of this server check at once: half the
/// cores, so the other half serves the reads and writes beside them.
static AT_ONCE: LazyLock<usize> = LazyLock::new(|| {
    std::thread::available_parallelism().map_or(1, |cores| cores.get().div_ceil(2))
});

/// The turns of [`AT_ONCE`], one for all imports together.
static TURNS: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(*AT_ONCE));

/// The checks of one import while they run. Dropping it, as an import that
/// fails or is cancelled does, starts no further check.
#[derive(Debug)]
pub(super) struct Checking {
    /// The versions noted without a check, for lack of their template.
    noted: Vec<NoticedVersion>,
    /// The versions that name an image the object store does not hold.
    images: Vec<NoticedVersion>,
    /// The images the parties beside them name so, which keep no notice.
    party_images: usize,
    /// The images the import names without their bytes, held or not.
    named_images: usize,
    /// The one task that hands the compositions to the CPU pool.
    task: JoinSet<Result<Vec<NoticedVersion>, CpuPoolError>>,
}

/// One composition version to check.
struct Job {
    /// The version, its notices still to be found.
    version: NoticedVersion,
    /// Its content.
    data: Arc<Value>,
    /// Whether it is `553|incomplete|`, whose lower bounds are relaxed.
    incomplete: bool,
    /// The specification generations this server runs.
    profile: SpecProfile,
    /// The template it names, `None` when it names none.
    template: Option<(String, Arc<WebTemplate>)>,
    /// Why no terminology server is asked for a code of a bound value set.
    unasked: Unchecked,
}

impl Job {
    /// The version with what the check of a commit finds in it.
    fn checked(mut self) -> NoticedVersion {
        let mut found = canonical_composition_messages(self.profile, &self.data, self.incomplete);
        let mut notices = Vec::new();
        if let Some((_, template)) = &self.template {
            let conformance = if self.incomplete {
                validation::conformance_incomplete(&self.data, template)
            } else {
                validation::conformance(&self.data, template)
            };
            found.extend(conformance.violations);
            notices.extend(conformance.unchecked.into_iter().map(Notice::from));
            let of_a_slot = conformance.unasked.into_iter();
            notices.extend(of_a_slot.map(|check| Notice::unasked(check, Unchecked::MayFillSlot)));
            let bound = conformance.bound.into_iter();
            notices.extend(bound.map(|check| Notice::unasked(check, self.unasked)));
        }
        let mut violations: Vec<Violation> = found
            .into_iter()
            .map(|one| Violation::from(InvariantViolation::at(one.path, one.message)))
            .collect();
        if violations.is_empty() {
            violations.extend(later_than_profile(self.profile, &self.data).map(Violation::from));
        }
        if !violations.is_empty() {
            notices.push(Notice::TemplateRefused {
                counted: true,
                template_id: self.template.map(|(id, _)| id),
                violations,
            });
        }
        self.version.notices = notices;
        self.version
    }
}

/// The step a check that never ended leaves in the log.
const UNFINISHED: &str = "checking the imported versions";

/// Runs `job` once it has its turn among the imports and in the CPU pool.
async fn check(job: Job) -> Result<NoticedVersion, CpuPoolError> {
    // NOTE: our own design, the semaphore is never closed; a check without a turn would still
    // stand under the CPU pool's own bound.
    let _turn = TURNS.acquire().await.ok();
    cpu_pool::run(move || job.checked()).await
}

impl Checking {
    /// Starts the check of `jobs`.
    fn start(noted: Vec<NoticedVersion>, jobs: Vec<Job>) -> Self {
        let mut task = JoinSet::new();
        if !jobs.is_empty() {
            task.spawn(async move {
                let mut running =
                    futures::stream::iter(jobs.into_iter().map(check)).buffer_unordered(*AT_ONCE);
                let mut found = Vec::new();
                while let Some(one) = running.next().await {
                    let one = one?;
                    if !one.notices.is_empty() {
                        found.push(one);
                    }
                }
                Ok(found)
            });
        }
        Self {
            noted,
            images: Vec::new(),
            party_images: 0,
            named_images: 0,
            task,
        }
    }

    /// Writes the notices of every version on `tx`, the transaction that holds
    /// those versions, once the last check has ended: how many images the import names
    /// without bringing their bytes, and the count over all, with the `waiting`
    /// holds that are not in force.
    ///
    /// # Errors
    /// [`ServiceError::Internal`] when the runtime shuts down first, and a
    /// database failure of the write.
    pub(super) async fn recorded(
        self,
        tx: &mut PgConnection,
        waiting: usize,
    ) -> Result<(usize, ImportNotices), ServiceError> {
        let (party_images, named_images) = (self.party_images, self.named_images);
        let found = self.found().await?;
        crate::storage::version_notice::record_imported(tx, &found).await?;
        let mut counted = ImportNotices::of(&found);
        counted.image_missing += party_images;
        counted.holds_not_in_force = waiting;
        Ok((named_images, counted))
    }

    /// Every version with a notice, once the last check has ended.
    async fn found(mut self) -> Result<Vec<NoticedVersion>, ServiceError> {
        while let Some(ended) = self.task.join_next().await {
            let found = match ended {
                Ok(found) => found.map_err(|e| ServiceError::internal(UNFINISHED, e))?,
                Err(failed) if failed.is_panic() => std::panic::resume_unwind(failed.into_panic()),
                Err(failed) => return Err(ServiceError::internal(UNFINISHED, failed)),
            };
            self.noted.extend(found);
        }
        Ok(merged(self.noted, self.images))
    }
}

/// `noted` with the notices of `more`, each version once.
fn merged(mut noted: Vec<NoticedVersion>, more: Vec<NoticedVersion>) -> Vec<NoticedVersion> {
    let place = |version: &NoticedVersion| {
        (
            version.vo_id,
            version.creating_system_id.clone(),
            version.tree.columns(),
        )
    };
    let held: BTreeMap<_, usize> = noted.iter().map(place).zip(0..).collect();
    for version in more {
        match held.get(&place(&version)).and_then(|at| noted.get_mut(*at)) {
            Some(same) => same.notices.extend(version.notices),
            None => noted.push(version),
        }
    }
    noted
}

/// What this server has of the template a composition names.
#[derive(Clone)]
enum Held {
    /// The template, ready to check against.
    Built(Arc<WebTemplate>),
    /// No operational template of that name.
    Missing,
    /// A template that cannot be built, with why.
    Unusable(String),
}

impl FerroEhrService {
    /// Starts the check of every composition version of `containers`, beside
    /// whatever the import does next. The templates are read here, and the object
    /// store is asked here for the images `containers` and `parties` name, so the
    /// check itself waits for nothing but the processor.
    ///
    /// # Errors
    /// A storage failure of a template's read, and as [`Self::imported_images`].
    pub(super) async fn check_beside(
        &self,
        containers: &[ImportContainer],
        parties: &[ImportContainer],
    ) -> Result<Checking, ServiceError> {
        let (images, named) = self.imported_images(Kind::Composition, containers).await?;
        let (of_parties, party_named) = self.imported_images(Kind::Person, parties).await?;
        let unasked = match self.terminology_server() {
            Some(_) => Unchecked::ServerNotAsked,
            None => Unchecked::NoTerminologyServer,
        };
        let mut held: BTreeMap<String, Held> = BTreeMap::new();
        let (mut noted, mut jobs) = (Vec::new(), Vec::new());
        // Collected, since the borrows of a lazy chain held over an await are not `Send`
        // for every lifetime.
        let versions: Vec<(VoId, &ImportVersion)> = containers
            .iter()
            .filter(|container| container.kind == Kind::Composition)
            .flat_map(|container| {
                container
                    .versions
                    .iter()
                    .map(move |version| (container.vo_id, version))
            })
            .filter(|(_, version)| !version.data.is_null())
            .collect();
        for (vo_id, version) in versions {
            let template_id = stated_template(&version.data).map(str::to_owned);
            let found = match &template_id {
                None => None,
                Some(id) => {
                    if let Some(known) = held.get(id) {
                        Some(known.clone())
                    } else {
                        let read = self.held(id).await?;
                        held.insert(id.clone(), read.clone());
                        Some(read)
                    }
                }
            };
            let template = match (template_id, found) {
                (Some(id), Some(Held::Built(template))) => Some((id, template)),
                (Some(template_id), Some(Held::Missing)) => {
                    let notice = Notice::TemplateMissing {
                        counted: true,
                        template_id,
                    };
                    noted.push(noticed(vo_id, version, vec![notice]));
                    continue;
                }
                (Some(id), Some(Held::Unusable(message))) => {
                    let notice = Notice::TemplateRefused {
                        counted: true,
                        template_id: Some(id),
                        violations: vec![Violation {
                            path: String::new(),
                            message,
                        }],
                    };
                    noted.push(noticed(vo_id, version, vec![notice]));
                    continue;
                }
                _ => None,
            };
            jobs.push(Job {
                version: noticed(vo_id, version, Vec::new()),
                data: Arc::clone(&version.data),
                incomplete: state::may_lack_values(&version.lifecycle_state),
                profile: self.spec_profile,
                template,
                unasked,
            });
        }
        let mut checking = Checking::start(noted, jobs);
        checking.images = images;
        checking.named_images = named + party_named;
        checking.party_images = of_parties.iter().map(|party| party.notices.len()).sum();
        Ok(checking)
    }

    /// The versions of `containers`, kept in the domain of `kind`, that name an
    /// image by a URI of this server's object store that it does not hold, with a
    /// notice for each, and how many images they name so at all.
    ///
    /// # Errors
    /// `503` while the deletion of one runs and when the object store does not
    /// answer; a storage failure.
    #[cfg(feature = "multimedia")]
    async fn imported_images(
        &self,
        kind: Kind,
        containers: &[ImportContainer],
    ) -> Result<(Vec<NoticedVersion>, usize), ServiceError> {
        let Some(engine) = &self.multimedia else {
            return Ok((Vec::new(), 0));
        };
        let mut naming: Vec<(VoId, &ImportVersion, Vec<String>)> = Vec::new();
        let mut named = std::collections::BTreeSet::new();
        for container in containers {
            for version in &container.versions {
                // NOTE: RM common master06, The Copy Operation: an import stores what the source
                // committed, so media that do not read name no image here and refuse nothing.
                let Ok(found) = engine.survey(&version.data) else {
                    continue;
                };
                if !found.named.is_empty() {
                    let uris = found.named.iter().map(|key| engine.store().uri_for(key));
                    naming.push((container.vo_id, version, uris.collect()));
                    named.extend(found.named);
                }
            }
        }
        let named: Vec<_> = named.into_iter().collect();
        let missing = self
            .missing_images(engine, kind, &named, &std::collections::BTreeSet::new())
            .await?
            .missing;
        let told = naming
            .into_iter()
            .filter_map(|(vo_id, version, uris)| {
                let notices: Vec<Notice> = uris
                    .into_iter()
                    .filter(|uri| missing.contains(uri))
                    .map(|uri| Notice::ImageMissing { counted: true, uri })
                    .collect();
                (!notices.is_empty()).then(|| noticed(vo_id, version, notices))
            })
            .collect();
        Ok((told, named.len()))
    }

    /// The slim twin: no object store is configured, so every URI is a reference
    /// outside this server.
    ///
    /// # Errors
    /// Infallible in this configuration.
    #[cfg(not(feature = "multimedia"))]
    #[expect(
        clippy::unused_async,
        clippy::unused_async_trait_impl,
        reason = "signature parity with the multimedia twin, which awaits"
    )]
    async fn imported_images(
        &self,
        _kind: Kind,
        _containers: &[ImportContainer],
    ) -> Result<(Vec<NoticedVersion>, usize), ServiceError> {
        Ok((Vec::new(), 0))
    }

    /// What this server has of the template `template_id`.
    async fn held(&self, template_id: &str) -> Result<Held, ServiceError> {
        if !self.registered_templates.holds(template_id).await? {
            return Ok(Held::Missing);
        }
        match self.web_template(template_id).await {
            Ok(template) => Ok(Held::Built(template)),
            Err(ServiceError::Unprocessable { violation, .. }) => {
                Ok(Held::Unusable(violation.to_string()))
            }
            Err(e) => Err(e),
        }
    }
}

/// The identity of `version` of the object `vo_id`, with `notices`.
fn noticed(vo_id: VoId, version: &ImportVersion, notices: Vec<Notice>) -> NoticedVersion {
    NoticedVersion {
        vo_id,
        creating_system_id: version.creating_system_id.clone(),
        tree: version.tree,
        notices,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{AT_ONCE, Checking, Job, NoticedVersion, TURNS};
    use crate::ids::VoId;
    use crate::service::terminology::binding::tests::{bound_template, coded_instance};
    use crate::versioning::notice::{Notice, Unchecked};
    use crate::versioning::object_version_id::TreeId;

    /// The check of a composition whose one code stands in an external value set.
    fn job(unasked: Unchecked) -> Job {
        Job {
            version: NoticedVersion {
                vo_id: VoId(uuid::Uuid::from_u128(1)),
                creating_system_id: "source.example.org".to_owned(),
                tree: TreeId::trunk(1),
                notices: Vec::new(),
            },
            data: Arc::new(coded_instance("278149003")),
            incomplete: false,
            profile: super::SpecProfile::Development,
            template: Some(("Invented.Bound.v1".to_owned(), Arc::new(bound_template()))),
            unasked,
        }
    }

    /// The reasons nobody checked a code of `version`.
    fn reasons(version: &NoticedVersion) -> Vec<Unchecked> {
        version
            .notices
            .iter()
            .filter_map(|notice| match notice {
                Notice::NotChecked { reason, .. } => Some(*reason),
                _ => None,
            })
            .collect()
    }

    /// An import asks no terminology server, and says of each code that only
    /// the server could judge that it was not asked, or that there is none.
    #[test]
    fn a_code_only_a_terminology_server_knows_is_noted_as_not_asked() {
        for reason in [Unchecked::ServerNotAsked, Unchecked::NoTerminologyServer] {
            assert_eq!(reasons(&job(reason).checked()), [reason]);
        }
    }

    /// An import that fails or is cancelled drops its checks: those that have
    /// no turn yet never run, and let go of what they were to check.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn dropped_checks_that_have_no_turn_yet_never_run() {
        let every_turn = u32::try_from(*AT_ONCE).expect("the cores of a machine");
        let held = TURNS
            .acquire_many(every_turn)
            .await
            .expect("the semaphore is never closed");
        let waiting = job(Unchecked::ServerNotAsked);
        let data = Arc::clone(&waiting.data);
        let checking = Checking::start(Vec::new(), vec![waiting]);
        assert_eq!(Arc::strong_count(&data), 2, "the check waits for its turn");
        drop(checking);
        let let_go = async {
            while Arc::strong_count(&data) > 1 {
                tokio::task::yield_now().await;
            }
        };
        tokio::time::timeout(std::time::Duration::from_secs(30), let_go)
            .await
            .expect("the dropped check lets go of the composition");
        drop(held);
    }

    /// The checks of one import leave turns for the rest of the server.
    #[test]
    fn half_the_cores_at_most_check_for_imports() {
        let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        assert!(*AT_ONCE >= 1);
        assert!(*AT_ONCE * 2 <= cores + 1, "{} of {cores}", *AT_ONCE);
    }
}
