// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The archetype specialisation-lineage index over the ADL2/OPT2 artefact
//! store — the read the AQL planner takes before lowering a query.
//!
//! BASE Artefact Identification, Referencing §Supporting Archetype-based
//! Querying: "for
//! specialised archetypes, the specialisation lineage can only be obtained from
//! the operational form of the archetype, found in the template used to create
//! the data". The `specialize` parent of every uploaded artefact is extracted
//! by the `openehr-adl` engine at validation time and stored alongside it
//! (`adl2_artefact.parent_hrid`), so resolving the lineage is one small indexed
//! read rather than a re-parse of every stored source.
//!
//! No openEHR spec governs the caching: our own design. The index is memoised
//! in the replica's generation of definition copies
//! (`crate::service::definition::copies`), which a request replaces when it
//! reads a newer definition revision, so an AQL execution does not pay the
//! read per query and never widens a predicate with a superseded graph.

use std::collections::BTreeSet;
use std::sync::Arc;

use ferrohealth_health::registry::{Check, HealthIndicator, Outcome};

use crate::aql::lineage::ArchetypeLineage;
use crate::aql::lineage::unplaced::Unplaced;
use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::storage::adl2_repo;
use crate::storage::error::StorageError;

/// In-process memo of the resolved [`ArchetypeLineage`]. Single-entry (the
/// index is store-wide, not per-key).
pub(crate) type ArchetypeLineageCache = moka::future::Cache<(), Arc<ArchetypeLineage>>;

/// Build the lineage memo of one generation of definition copies.
pub(crate) fn archetype_lineage_cache() -> ArchetypeLineageCache {
    moka::future::Cache::builder().max_capacity(1).build()
}

impl FerroEhrService {
    /// The stored archetype specialisation graph, memoised in the current
    /// generation of definition copies.
    ///
    /// # Errors
    ///
    /// `service_overloaded` (`503`) when the artefact store does not answer:
    /// a query answered with a narrower index would match fewer rows than the
    /// store holds, so it is refused instead.
    pub(crate) async fn archetype_lineage(&self) -> Result<Arc<ArchetypeLineage>, ServiceError> {
        let generation = self.definitions.current();
        // `try_get_with` is moka's single-flight: concurrent misses share one
        // artefact-store read instead of stampeding it.
        let loading = generation
            .lineage
            .try_get_with((), self.load_archetype_lineage());
        crate::db::acquire::awaiting(loading)
            .await
            .map_err(|error| {
                ServiceError::overloaded("the archetype lineage could not be read", error)
            })
    }

    /// Reads the index at start and names in the log each artefact whose place
    /// in it is unknown, so an operator finds it before a query does. A failed
    /// read is logged; the first query reads again.
    pub async fn report_unplaced_archetypes(&self) {
        let lineage = match self.archetype_lineage().await {
            Ok(lineage) => lineage,
            Err(error) => {
                tracing::warn!(
                    error = %crate::error::ErrorChain::new(&error),
                    "the archetype lineage could not be read at start"
                );
                return;
            }
        };
        for unplaced in lineage.unplaced() {
            if unplaced.is_named() {
                tracing::error!(
                    artefact = unplaced.artefact,
                    parent = unplaced.parent,
                    "a stored archetype declares a parent that does not read: a query on an \
                     archetype it may specialise is refused until `ferroehr definitions \
                     repair-artefact` has repaired it"
                );
            } else {
                tracing::error!(
                    artefact = unplaced.artefact,
                    parent = unplaced.parent,
                    "a stored archetype has an identifier that does not read: no query can name it \
                     until `ferroehr definitions repair-artefact` has repaired it"
                );
            }
        }
    }

    /// Read every stored `specialize` edge and resolve it into the index, with the
    /// ids templates are stored under.
    async fn load_archetype_lineage(&self) -> Result<Arc<ArchetypeLineage>, StorageError> {
        let (mut edges, mut templates) = (Vec::new(), BTreeSet::new());
        for (id, parent) in adl2_repo::edges_and_templates(&self.pool).await? {
            match parent {
                Some(parent) => edges.push((id, parent)),
                None => drop(templates.insert(id)),
            }
        }
        let lineage = ArchetypeLineage::from_parent_edges(edges).with_templates(templates);
        Ok(Arc::new(lineage))
    }
}

/// `archetype_lineage`: whether the place of every stored archetype among its
/// parents is known.
///
/// It reads `DEGRADED` while one is not, naming the first and what is refused
/// meanwhile, and never takes the instance out of rotation. No openEHR spec
/// governs health probes: our own design.
#[derive(Debug)]
pub struct ArchetypeLineageHealth {
    service: Arc<FerroEhrService>,
}

impl ArchetypeLineageHealth {
    /// Constructs over `service`.
    #[must_use]
    pub const fn new(service: Arc<FerroEhrService>) -> Self {
        Self { service }
    }
}

impl HealthIndicator for ArchetypeLineageHealth {
    fn name(&self) -> &'static str {
        "archetype_lineage"
    }

    fn check(&self) -> Check<'_> {
        Box::pin(async move {
            match self.service.archetype_lineage().await {
                Ok(lineage) => judge(lineage.unplaced()),
                Err(_) => Outcome::degraded("the archetype lineage could not be read"),
            }
        })
    }
}

/// The outcome of the artefacts `unplaced`: the first whose data a query can
/// miss, else the first with no readable identifier.
fn judge(unplaced: &[Unplaced]) -> Outcome {
    let first = unplaced
        .iter()
        .find(|one| one.is_named())
        .or_else(|| unplaced.first());
    let Some(first) = first else {
        return Outcome::up();
    };
    let consequence = if first.is_named() {
        "declares a parent that does not read, so a query on an archetype it may specialise is \
         refused until `ferroehr definitions repair-artefact` has repaired it"
    } else {
        "has an identifier that does not read, so no query can name it until `ferroehr definitions \
         repair-artefact` has repaired it"
    };
    let others = match unplaced.len().saturating_sub(1) {
        0 => String::new(),
        others => format!("; {others} more are in the log of the start"),
    };
    Outcome::degraded(format!(
        "the stored archetype {} {consequence}{others}",
        first.artefact
    ))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use ferrohealth_health::document::State;

    use super::{archetype_lineage_cache, judge};
    use crate::aql::lineage::ArchetypeLineage;
    use crate::memory::held;

    #[test]
    fn the_indicator_degrades_on_an_artefact_with_no_known_place() {
        let readable = "openEHR-EHR-OBSERVATION.hdl_result.v1.0.0";
        let of = |edges: &[(&str, &str)]| {
            judge(ArchetypeLineage::from_parent_edges(edges.iter().copied()).unplaced())
        };
        assert_eq!(of(&[]).state(), State::Up);
        for edge in [(readable, "damaged"), ("damaged", readable)] {
            let outcome = of(&[edge]);
            assert_eq!(outcome.state(), State::Degraded);
            assert!(format!("{outcome:?}").contains(edge.0), "{outcome:?}");
        }
    }

    /// The memo holds one index at most, and an index it dropped is read
    /// again as the store holds it (#5926).
    #[tokio::test]
    async fn the_memo_holds_one_index_and_reads_a_dropped_one_again() {
        let cache = archetype_lineage_cache();
        let reads = AtomicUsize::new(0);
        for round in 0..4 {
            let index = cache
                .get_with((), async {
                    reads.fetch_add(1, Ordering::Relaxed);
                    Arc::new(ArchetypeLineage::from_parent_edges([(
                        "org.a::openEHR-EHR-OBSERVATION.hdl_result.v1.0.0",
                        "openEHR-EHR-OBSERVATION.lipid_panel.v1.2.0",
                    )]))
                })
                .await;
            assert!(!index.is_empty(), "round {round}: the store's index");
            cache.run_pending_tasks().await;
            let memo = held(&cache);
            assert_eq!(memo.entries, 1, "round {round}: {memo:?}");
            assert!(memo.bytes > 0, "{memo:?}");
            cache.invalidate(&()).await;
        }
        assert_eq!(
            reads.load(Ordering::Relaxed),
            4,
            "each dropped index is read again"
        );
    }
}
