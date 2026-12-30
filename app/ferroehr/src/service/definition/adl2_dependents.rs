// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The stored ADL2 artefacts that depend on another one, which the delete
//! refuses to leave without it.
//!
//! An artefact depends on another when it compiles to its operational
//! template with the other stored and does not compile without it: a
//! template or archetype that fills a slot with it or names it through
//! `use_archetype`, a specialisation child, and every artefact built on one of
//! those. AOM2 VARXR (`AM/docs/AOM2/master04.5-constraint_model-class_definitions.adoc`
//! §Validity Rules: `C_ARCHETYPE_ROOT`) requires each archetype reference to
//! "refer to an artefact that can be found in the current repository", and
//! OPT2 (`AM/docs/OPT2/master03-opt_raw.adoc` §Archetype References) resolves
//! every one of them, to the stored release BASE Artefact Identification
//! (`BASE/docs/artefact_identification/master07-referencing.adoc`
//! §Referencing) names.

use std::sync::Arc;

use openehr_adl::artefact::ArchetypeRepository;
use openehr_adl::copies::MAX_COPIED_BYTES;
use openehr_adl::opt::{OptError, create_opt, unresolved_constituents};
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use sqlx::PgConnection;

use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::storage::adl2_repo::{self, ArtefactRow, OPERATIONAL_TEMPLATE_KIND};

use super::adl2_engine::on_engine_stack;
use super::adl2_resolution::parse_stored;

impl FerroEhrService {
    /// Refuse the delete of the stored ADL2 artefact `hrid` while another
    /// stored artefact depends on it, naming every one of them.
    ///
    /// NOTE: ITS-REST `specifications/docs/overview/Requests_and_responses.md`
    /// §HTTP status codes, `409` "might generate … a conflict"; no openEHR spec
    /// governs this delete (the Definition API declares none): our own design.
    ///
    /// # Errors
    ///
    /// - Another stored artefact depends on `hrid` → `Conflict` (`409`).
    /// - A database failure, or the engine thread failing → `500`.
    pub(super) async fn adl2_refuse_in_use(
        &self,
        conn: &mut PgConnection,
        hrid: &str,
    ) -> Result<(), ServiceError> {
        let rows = adl2_repo::artefacts(conn).await?;
        let target = hrid.to_owned();
        let stores = move || Arc::new(Stores::beside(&target, rows, MAX_COPIED_BYTES));
        let stores = on_engine_stack(stores).await?;
        let mut dependents = Vec::new();
        for user in 0..stores.users.len() {
            // Each is a turn of its own, so a request that waits for one gets in between, and
            // a deletion whose request is gone stops here.
            let stores = Arc::clone(&stores);
            dependents.extend(on_engine_stack(move || stores.dependent(user)).await?);
        }
        if dependents.is_empty() {
            return Ok(());
        }
        Err(ServiceError::conflict(format!(
            "ADL2 artefact '{hrid}' is still needed by {} stored artefact(s): {}; \
             delete those before deleting it",
            dependents.len(),
            dependents.join(", ")
        )))
    }
}

/// The store with an artefact to be deleted and without it.
struct Stores {
    /// Every other stored artefact that is compiled, by its HRID.
    users: Vec<(String, Archetype)>,
    with: ArchetypeRepository,
    without: ArchetypeRepository,
}

impl Stores {
    /// Those of `target`, of `rows`, every stored artefact, where one result copies `limit`
    /// bytes at most.
    ///
    /// Each user compiles against every stored release ([`ArchetypeRepository`]), so another
    /// stored release of `target`'s major version keeps its users resolving.
    fn beside(target: &str, rows: Vec<ArtefactRow>, limit: usize) -> Self {
        let is_target = |hrid: &str| hrid.eq_ignore_ascii_case(target);
        let mut users = Vec::new();
        let mut with = ArchetypeRepository::default().with_max_copied_bytes(limit);
        let mut without = with.clone();
        for ArtefactRow { hrid, kind, adl } in rows {
            let Some(stored) = parse_stored(&adl) else {
                continue;
            };
            if !is_target(&hrid) {
                without.insert(stored.clone());
                // A stored `operational_template` inlines every constituent and so
                // needs none of them stored (OPT2 `master02-overview.adoc`: a
                // top-level standalone artefact).
                if kind != OPERATIONAL_TEMPLATE_KIND {
                    users.push((hrid, stored.clone()));
                }
            }
            with.insert(stored);
        }
        Self {
            users,
            with,
            without,
        }
    }

    /// The HRID of the user at `index`, if it compiles with the artefact stored and does not
    /// without it.
    ///
    /// One that does not compile even with it is not counted. One that copies too much has no
    /// result to compare, so what it refers to is compared.
    fn dependent(&self, index: usize) -> Option<String> {
        let (hrid, user) = self.users.get(index)?;
        let needs = match create_opt(user, &self.with) {
            Ok(_) => create_opt(user, &self.without).is_err(),
            Err(OptError::TooManyCopies(_)) => {
                unresolved_constituents(user, &self.with)
                    != unresolved_constituents(user, &self.without)
            }
            Err(_) => false,
        };
        needs.then(|| hrid.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::{ArtefactRow, Stores, parse_stored};
    use crate::error::ServiceError;
    use crate::service::definition::adl2_engine::within_limits;
    use crate::service::definition::adl2_resolution::repository_of;

    const PART: &str = "openEHR-EHR-CLUSTER.part.v1.0.0";
    const ONCE: &str = "openEHR-EHR-CLUSTER.once.v1.0.0";
    const TWICE: &str = "openEHR-EHR-CLUSTER.twice.v1.0.0";

    /// The archetype `hrid` of a CLUSTER that holds `items`.
    fn row(hrid: &str, items: &str) -> ArtefactRow {
        let adl = format!(
            "archetype (adl_version=2.4.0; rm_release=1.1.0)\n    {hrid}\n\n\
             language\n    original_language = <[ISO_639-1::en]>\n\n\
             description\n    lifecycle_state = <\"unmanaged\">\n\n\
             definition\n    CLUSTER[id1] matches {{ items matches {{ {items} }} }}\n\n\
             terminology\n    term_definitions = <\n        [\"en\"] = <\n            \
             [\"id1\"] = <text = <\"Root\"> description = <\"Root\">>\n        >\n    >\n"
        );
        ArtefactRow {
            hrid: hrid.to_owned(),
            kind: "archetype".to_owned(),
            adl,
        }
    }

    /// One archetype of two nodes, one that uses it once, and one that uses it twice.
    fn rows() -> Vec<ArtefactRow> {
        let first = format!("use_archetype CLUSTER[id2, {PART}]");
        let second = format!("use_archetype CLUSTER[id3, {PART}]");
        vec![
            row(PART, "ELEMENT[id2]"),
            row(ONCE, &first),
            row(TWICE, &format!("{first} {second}")),
        ]
    }

    /// Every artefact of `rows` that needs `target`, in their order.
    fn dependents_of(target: &str, rows: Vec<ArtefactRow>, limit: usize) -> Vec<String> {
        let stores = Stores::beside(target, rows, limit);
        (0..stores.users.len())
            .filter_map(|user| stores.dependent(user))
            .collect()
    }

    /// The least limit [`within_limits`] takes the artefact `row` with.
    fn least(row: usize) -> usize {
        let artefact = parse_stored(&rows()[row].adl).expect("the fixture parses");
        let parts = repository_of(rows().iter().filter_map(|row| parse_stored(&row.adl)));
        let (mut refused, mut taken) = (0, 1 << 20);
        while taken - refused > 1 {
            let limit = usize::midpoint(refused, taken);
            match within_limits(&artefact, &parts.clone().with_max_copied_bytes(limit)) {
                Ok(()) => taken = limit,
                Err(_) => refused = limit,
            }
        }
        taken
    }

    /// An artefact that is over the limit needs its parts as before, and is itself free to go.
    #[test]
    fn an_artefact_over_the_limit_keeps_its_parts() {
        assert!(least(1) < least(2), "two uses copy more than one");
        for limit in [least(2), least(1), 0] {
            assert_eq!(dependents_of(PART, rows(), limit), [ONCE, TWICE]);
            assert_eq!(dependents_of(TWICE, rows(), limit), Vec::<String>::new());
        }
    }

    /// The server never compiles an `operational_template`, so no limit refuses one.
    #[test]
    fn an_operational_template_is_not_counted() {
        let source = rows()[2]
            .adl
            .replace("archetype (", "operational_template (");
        let stored = parse_stored(&source).expect("the fixture parses");
        let parts = repository_of(rows().iter().filter_map(|row| parse_stored(&row.adl)));
        assert!(within_limits(&stored, &parts.with_max_copied_bytes(0)).is_ok());
    }

    #[test]
    fn an_artefact_over_the_limit_is_refused_and_one_with_a_missing_part_is_not() {
        let twice = parse_stored(&rows()[2].adl).expect("the fixture parses");
        let parts = || repository_of(rows().iter().filter_map(|row| parse_stored(&row.adl)));
        assert!(within_limits(&twice, &parts().with_max_copied_bytes(least(2))).is_ok());
        let refused = within_limits(&twice, &parts().with_max_copied_bytes(least(2) - 1));
        assert!(
            matches!(refused, Err(ServiceError::Unprocessable { .. })),
            "{refused:?}"
        );
        assert!(within_limits(&twice, &repository_of([])).is_ok());
    }
}
