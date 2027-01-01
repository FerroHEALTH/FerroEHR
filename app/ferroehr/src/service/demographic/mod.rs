// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The DEMOGRAPHIC (PARTY + `PARTY_RELATIONSHIP`) service module.
//!
//! The platform crate's DEMOGRAPHIC group, behind the ITS-REST Demographic API, over the shared
//! [`crate::versioning`] change-control machinery, with no EHR scope
//! (`ehr_id = None`; a party has no owning EHR — our own design). Parties
//! (PERSON / ORGANISATION / GROUP / AGENT / ROLE) and `PARTY_RELATIONSHIP`s are
//! versioned objects in the demographics repository.
//!
//! Every storage call on this path goes through
//! `FerroEhrService::demographic_pool`, never `pool`: the two pools differ only
//! in `search_path`, so the same storage functions read and write the
//! `demographic` schema here and the clinical one everywhere else. Parties are
//! physically separated from clinical content and, when the deployment
//! configures `[database].demographic_url`, reachable only by their own database role
//! (GDPR Art. 4(5) and Art. 32(1)(a)). No openEHR spec governs storage layout
//! or database roles — our own design/extension; the wire contract and the
//! change-control semantics are unchanged.
//!
//! One file per concern:
//! - `types` — the public [`types::PartyKind`] resource-family key,
//! - `validate` — the inbound-body RM/BASE invariant checks and the
//!   CONTRIBUTION-path validator entry points,
//! - `support` — the shared seam onto [`crate::versioning`] (kind mapping,
//!   ehr-less version loads, commit audits, canonical wire assembly),
//! - `party` — party CRUD,
//! - `relationship` — relationship CRUD, the one surface absent from the released Demographic API (our extension),
//! - `care_relationship` and `care_visible` — a care relationship, each read decided per subject it reveals,
//! - `versioned` — the `VERSIONED_PARTY` read surface,
//! - `contribution` — the demographic (ehr-less) CONTRIBUTION,
//! - `tags` — the demographic `ITEM_TAG` surface,
//! - `patient_numbers`: whether a patient is found by their number, at the start and for health,
//! - `template` — the template layer of a party of a mapped template,
//! - `api` — the public `FerroEhrService` seam the ITS-REST adapter calls.
//!
//! The wire contract is the Demographic API of ITS-REST Release-1.1.0
//! (DEVELOPMENT lifecycle within the released spec), whose
//! status/`ETag`/`Location`/`Prefer`/`If-Match`/deleted-read semantics are
//! identical to the EHR group by the spec's own design.
//!
//! Three design points:
//! - The wire seam carries a bare RM party, wrapped in its commit envelope
//!   server-side, and `lifecycle_state` defaults to `532|complete|`.
//! - A party is validated against a template only when the shared party
//!   mapping names it ([`template::MappedPartyTemplates`]), with the RM common
//!   master06 §Incomplete Content relaxation; every other party is judged on
//!   RM validity alone (`422`), so its template id is not resolved.
//! - `PARTY.reverse_relationships` (`party.adoc`
//!   §`Reverse_relationships_validity`) is derived from the inline
//!   `relationships` of other parties through the `party_relationship_target`
//!   index, and a stable-profile read serves it (RM 1.1.0 only; RM 1.2.0 makes
//!   it a function).
//!
//! Spec oracles for the RM-level rules enforced here:
//! - `docs/specs/openehr/RM/docs/UML/classes/org.openehr.rm.demographic.party.adoc`
//!   (PARTY invariants `Identities_valid`, `Contacts_valid`,
//!   `Relationships_validity`, `Uid_mandatory`),
//!   `…demographic.actor.adoc` (`Roles_valid`), `…demographic.role.adoc`
//!   (`Capabilities_valid`, `performer`),
//!   `…demographic.party_relationship.adoc` (`source`/`target`),
//! - `docs/specs/openehr/BASE/docs/UML/classes/org.openehr.base.base_types.party_ref.adoc`
//!   (`PARTY_REF.Type_validity`) + `…object_ref.adoc` (`OBJECT_REF.namespace`).

pub mod adopt;
pub mod care_relationship;
pub mod default_definitions;
pub mod group_provision;
pub mod group_write;
pub mod identity_feed;
pub mod jit;
pub mod mapped_write;
pub mod mapping;
pub mod party_set;
pub mod precondition;
pub mod provision;
pub mod rekey;
pub mod reverse;
pub mod scim_written;
pub mod source;
pub mod template;
pub mod types;
pub mod user_lifecycle;
pub mod user_roles;
pub mod user_write;

mod apart;
mod api;
pub(crate) mod care_query;
mod care_role;
pub(crate) mod care_visible;
mod care_writer;
mod contact_erasure;
mod contribution;
mod gated;
mod held;
pub(in crate::service) mod latest_heads;
mod membership_move;
mod party;
pub mod patient_numbers;
mod relationship;
mod representatives;
mod support;
mod tags;
pub(crate) mod validate;
mod versioned;
mod written;

// The commit-path validators the CONTRIBUTION engine (`validate_for_commit`,
// `service/ehr/composition_validate.rs`) dispatches to once the
// versioned-object kind is known from the payload `_type`.
