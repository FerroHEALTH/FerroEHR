// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! [`LocalPartySource`]: the `local` party source of `ferrohealth-smart`.
//!
//! It reads the binding side table on the party pool, and holds what it read
//! in this replica's copy ([`crate::party_binding::live::LiveBindings`]) until
//! a change drops it.
//! It reports every `PERSON` whose live key row carries the query's issuer,
//! type and value, with the state of its head, its markers (`professional`
//! for a professional `ROLE` valid today, `representative` for a recorded
//! representation relationship), the groups it belongs to under the query's
//! group issuer, and the subjects of its live representation relationships.
//! A key that only a deleted `PERSON` carried is [`Lookup::Deprovisioned`].
//! The read runs on the party pool and its database role, so the clinical
//! side gains no read of the party schema. No openEHR spec governs resolving
//! a login to a party: our own design.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use ferrohealth_smart::party::source::{Lookup, PartyRecord, PartySource, Query, SourceError};
use ferrohealth_smart::party::{Markers, Membership, PartyRef, PartyState, Represented};
use sqlx::PgPool;
use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::party_binding::grants::admission::Admission;
use crate::party_binding::grants::live::GrantsUnavailable;
use crate::party_binding::grants::live::revisions::{BindingsRead, stamps_read};
use crate::party_binding::live::{Filled, HeldBindings, LiveBindings, LookupKey};
use crate::party_binding::lookup::{self, KeyRow, LookupError};
use crate::service::FerroEhrService;
use crate::service::demographic::jit::ProvisionalPerson;
use crate::storage::error::StorageError;

/// The RM class of a bound party.
const PERSON: &str = "PERSON";
/// The RM class of a group a party belongs to.
const GROUP: &str = "GROUP";

/// A party source that also reads the name a bound `PERSON`'s committer
/// carries.
pub trait BindingSource: PartySource {
    /// Returns the name of the bound `PERSON` `party` at the name path of the
    /// party mapping, `None` when it has none.
    fn person_name<'a>(
        &'a self,
        _party: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<Option<String>, SourceError>> + Send + 'a>> {
        Box::pin(async { Ok(None) })
    }

    /// The admission rules in force for the first logins of the token issuer
    /// `issuer`: the `create_at_login` grants naming it
    /// ([`crate::party_binding::grants::live::LiveGrants::admissions`]). A
    /// source that creates no `PERSON` holds none.
    ///
    /// # Errors
    /// [`GrantsUnavailable`] when the grants must be read and the party store
    /// cannot answer.
    fn admissions<'a>(
        &'a self,
        _issuer: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<Admission>, GrantsUnavailable>> + Send + 'a>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Creates the provisional `PERSON` `person` a first login with no party
    /// asks for, returning its container.
    ///
    /// # Errors
    /// The refusals of [`crate::service::FerroEhrService::create_provisional_person`];
    /// a source that writes no party refuses every creation.
    fn create_provisional(
        &self,
        person: ProvisionalPerson,
    ) -> Pin<Box<dyn Future<Output = Result<Uuid, ServiceError>> + Send + '_>> {
        let issuer = person.login_issuer;
        Box::pin(async move {
            Err(ServiceError::not_permitted(format!(
                "this party source creates no PERSON at a first login of {issuer}"
            )))
        })
    }
}

/// The party source over the binding side table.
#[derive(Debug, Clone)]
pub struct LocalPartySource {
    /// The party pool, whose role is the only one that reads the side table.
    pool: PgPool,
    /// The `PARTY_REF.namespace` a reported party is named under.
    namespace: String,
    /// The mapping whose name paths name a bound `PERSON`.
    mapping: Arc<crate::party_binding::BindingMapping>,
    /// The service a provisional `PERSON` is created through; `None` for a
    /// source that creates none.
    creator: Option<Arc<FerroEhrService>>,
    /// This replica's copy of the lookups and names; `None` reads the store
    /// on every request.
    live: Option<Arc<LiveBindings>>,
    /// This replica's caller facts copy, whose snapshot the request's one
    /// read of the store's revisions is judged against; `None` for none.
    facts: Option<Arc<crate::party_binding::grants::live::LiveGrants>>,
}

impl LocalPartySource {
    /// Returns the source reading the side table on the party pool `pool`,
    /// naming each party under `namespace`.
    #[must_use]
    pub fn new(pool: PgPool, namespace: impl Into<String>) -> Self {
        Self {
            pool,
            namespace: namespace.into(),
            mapping: Arc::default(),
            creator: None,
            live: None,
            facts: None,
        }
    }

    /// Returns this source reading the store's revisions against the
    /// snapshot of the caller facts copy `facts`, so the request's one read
    /// serves that copy's check too.
    #[must_use]
    pub fn with_facts(
        mut self,
        facts: Arc<crate::party_binding::grants::live::LiveGrants>,
    ) -> Self {
        self.facts = Some(facts);
        self
    }

    /// Returns this source holding its lookups and names in `live`.
    #[must_use]
    pub fn with_live(mut self, live: Arc<LiveBindings>) -> Self {
        self.live = Some(live);
        self
    }

    /// Returns this source naming a bound `PERSON` at the name paths of
    /// `mapping`.
    #[must_use]
    pub fn with_mapping(mut self, mapping: Arc<crate::party_binding::BindingMapping>) -> Self {
        self.mapping = mapping;
        self
    }

    /// Returns this source creating a provisional `PERSON` at a first login
    /// through `service`.
    #[must_use]
    pub fn with_creator(mut self, service: Arc<FerroEhrService>) -> Self {
        self.creator = Some(service);
        self
    }

    /// Returns the name of the `PERSON` `party` at the name path of its
    /// template, from its head version; `None` when it has none. A name this
    /// replica holds is answered without a read.
    ///
    /// # Errors
    /// [`StorageError`] when the party pool cannot answer.
    pub async fn name(&self, party: Uuid) -> Result<Option<String>, StorageError> {
        match &self.live {
            Some(live) => live.name(party, self.read_name(party)).await,
            None => self.read_name(party).await,
        }
    }

    /// [`Self::name`] read from the party pool.
    async fn read_name(&self, party: Uuid) -> Result<Option<String>, StorageError> {
        let mut conn = acquire(&self.pool).await?;
        for (template, selectors) in &self.mapping.persons {
            let Some(name) = &selectors.name else {
                continue;
            };
            let found: Option<Option<String>> = sqlx::query_scalar(
                "SELECT jsonb_path_query_first(v.body::jsonb, $3::jsonpath, $4::jsonb) ->> 'value' \
                 FROM vo_head h \
                 JOIN version v ON v.tier = h.tier AND v.vo_id = h.vo_id \
                               AND v.sys_version = h.trunk_head_sys_version \
                 WHERE h.vo_id = $1 AND h.kind = 'PERSON' AND v.body IS NOT NULL \
                   AND lower(btrim(v.body::jsonb -> 'archetype_details' -> 'template_id' \
                                   ->> 'value')) = $2",
            )
            .bind(party)
            .bind(template)
            .bind(&name.json_path)
            .bind(&name.variables)
            .fetch_optional(&mut *conn)
            .await?;
            if let Some(found) = found {
                return Ok(found);
            }
        }
        Ok(None)
    }

    /// Returns what the side table holds for the key `value` of
    /// `identifier_type` under `issuer`, with the memberships under
    /// `group_issuer`, on `today` (`YYYY-MM-DD`), the date a `time_validity`
    /// is judged on.
    ///
    /// [`PartySource::lookup`] answers its [`Query`] through it on today's
    /// date.
    ///
    /// # Errors
    /// [`LookupError::Closed`] when `issuer`'s key space is not `active`, so
    /// the side table cannot say who carries the key, and
    /// [`LookupError::Storage`] when the party pool cannot answer; never an
    /// empty lookup.
    pub async fn read(
        &self,
        issuer: &str,
        identifier_type: &str,
        value: &str,
        group_issuer: Option<&str>,
        today: &str,
    ) -> Result<Lookup, LookupError> {
        let read = self.read_store(issuer, identifier_type, value, group_issuer, today);
        let Some(live) = self.live.as_ref().filter(|live| !live.unlistened()) else {
            // NOTE: our own design (#6851), a writing request's decision rests on a snapshot taken
            // no later than the rows it reads, which the store's revisions read gives.
            if crate::party_binding::request::writing() && !crate::party_binding::request::riding()
            {
                let held = self.facts.as_ref().map(|facts| facts.held_snapshot());
                let bindings = self.live.as_ref().map(|live| live.confirmed_at());
                crate::party_binding::request::revisions(
                    &self.pool,
                    held.as_ref(),
                    bindings.as_deref(),
                )
                .await?;
            }
            let filled = read.await?;
            crate::party_binding::request::consulted_all(filled.parties.iter().copied());
            return Ok(filled.lookup);
        };
        // NOTE: our own design (#6875), a held lookup is taken only when no binding stamp is unseen
        // at the store's revisions the request reads, or, in a ride, judged after the run (#6320).
        let store = if crate::party_binding::request::riding() {
            None
        } else {
            let held = self.facts.as_ref().map(|facts| facts.held_snapshot());
            let bindings = live.confirmed_at();
            let read = crate::party_binding::request::revisions(
                &self.pool,
                held.as_ref(),
                Some(&bindings),
            )
            .await?
            .bindings;
            Some(self.judged(read, &bindings).await?)
        };
        let key = LookupKey {
            issuer: issuer.to_owned(),
            identifier_type: identifier_type.to_owned(),
            value: value.to_owned(),
            group_issuer: group_issuer.map(str::to_owned),
            today: today.to_owned(),
        };
        live.lookup(key, store.as_ref(), read).await
    }

    /// The request's read of the binding stamps as the lookup copy at
    /// `bindings` takes it: a read made without the copy, whose newest stamp
    /// does not prove the copy current, is settled by an exact read of the
    /// stamps, so the copy is confirmed and holds what it reads (#6875).
    async fn judged(
        &self,
        read: BindingsRead,
        bindings: &HeldBindings,
    ) -> Result<BindingsRead, StorageError> {
        let BindingsRead::Unread { newest_stamp } = read else {
            return Ok(read);
        };
        if stamps_read(Some(bindings), newest_stamp).proves_current() {
            return Ok(BindingsRead::Seen);
        }
        let mut conn = acquire(&self.pool).await?;
        crate::party_binding::grants::store::read::stamps(&mut conn, bindings).await
    }

    /// [`Self::read`] from the party pool, with the parties of the rows it
    /// read.
    async fn read_store(
        &self,
        issuer: &str,
        identifier_type: &str,
        value: &str,
        group_issuer: Option<&str>,
        today: &str,
    ) -> Result<Filled, LookupError> {
        let mut conn = acquire(&self.pool).await.map_err(StorageError::from)?;
        let rows = lookup::key_rows(&mut conn, issuer, identifier_type, value, today).await?;
        let mut parties: Vec<Uuid> = rows.iter().map(|row| row.party_id).collect();
        let (live, tombstones): (Vec<KeyRow>, Vec<KeyRow>) =
            rows.into_iter().partition(|row| row.live);
        if live.is_empty() {
            let lookup = if tombstones.is_empty() {
                Lookup::Parties(Vec::new())
            } else {
                Lookup::Deprovisioned
            };
            return Ok(Filled { lookup, parties });
        }
        let ids: Vec<Uuid> = live.iter().map(|row| row.party_id).collect();
        let mut groups: BTreeMap<Uuid, Vec<Membership>> = BTreeMap::new();
        if let Some(issuer) = group_issuer {
            for row in lookup::memberships(&mut conn, &ids, issuer).await? {
                parties.push(row.group);
                groups.entry(row.member).or_default().push(Membership::new(
                    self.party(GROUP, row.group),
                    row.external_id,
                ));
            }
        }
        let representatives: Vec<Uuid> = live
            .iter()
            .filter(|row| row.representative)
            .map(|row| row.party_id)
            .collect();
        let mut subjects: BTreeMap<Uuid, Vec<Represented>> = BTreeMap::new();
        if !representatives.is_empty() {
            for row in lookup::representations(&mut conn, &representatives, today).await? {
                parties.push(row.subject_id);
                let subject = Represented::new(self.party(PERSON, row.subject_id));
                subjects
                    .entry(row.representative_id)
                    .or_default()
                    .push(match row.relationship {
                        Some(code) => subject.with_relationship(code),
                        None => subject,
                    });
            }
        }
        let records = live
            .into_iter()
            .map(|row| {
                let markers = Markers {
                    professional: row.professional,
                    representative: row.representative,
                };
                PartyRecord::new(
                    self.party(PERSON, row.party_id),
                    state(&row.lifecycle_state),
                    markers,
                )
                .with_memberships(groups.remove(&row.party_id).unwrap_or_default())
                .with_represents(subjects.remove(&row.party_id).unwrap_or_default())
            })
            .collect();
        Ok(Filled {
            lookup: Lookup::Parties(records),
            parties,
        })
    }

    /// The reference to the party `id` of `class`.
    fn party(&self, class: &str, id: Uuid) -> PartyRef {
        PartyRef::new(self.namespace.clone(), class, id.to_string())
    }
}

/// The state a head's `version_lifecycle_state` code reports (RM common
/// `master06-change_control_package.adoc` §Version Lifecycle, §Abandoned and
/// Inactive States).
fn state(code: &str) -> PartyState {
    match code {
        "553" => PartyState::Incomplete,
        "800" => PartyState::Inactive,
        "801" => PartyState::Abandoned,
        // NOTE: ck_binding_identifier_lifecycle_state admits only 532, 553, 800
        // and 801, so every other code is `532|complete|`.
        _ => PartyState::Active,
    }
}

/// Today's date in UTC, the date a `time_validity` is judged on.
///
/// `DV_DATE` carries no zone (RM `data_types` `DV_DATE`), so which zone a
/// date is read in is our own design: the server reads every date in UTC.
pub(crate) fn today() -> String {
    jiff::Timestamp::now()
        .to_zoned_datetime(jiff::tz::TimeZone::UTC)
        .date()
        .to_string()
}

impl PartySource for LocalPartySource {
    fn lookup<'a>(
        &'a self,
        query: &'a Query<'a>,
    ) -> Pin<Box<dyn Future<Output = Result<Lookup, SourceError>> + Send + 'a>> {
        Box::pin(async move {
            self.read(
                query.identifier_issuer,
                query.identifier_type,
                query.value,
                query.group_identifier_issuer,
                &today(),
            )
            .await
            .map_err(SourceError::new)
        })
    }
}

impl BindingSource for LocalPartySource {
    fn person_name<'a>(
        &'a self,
        party: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<Option<String>, SourceError>> + Send + 'a>> {
        Box::pin(async move {
            // NOTE: the local source names each party by its container's UUID, so
            // another id names no PERSON of this store and no name.
            let Ok(id) = party.parse::<Uuid>() else {
                return Ok(None);
            };
            self.name(id).await.map_err(SourceError::new)
        })
    }

    fn admissions<'a>(
        &'a self,
        issuer: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<Admission>, GrantsUnavailable>> + Send + 'a>> {
        Box::pin(async move {
            let Some(service) = &self.creator else {
                return Ok(Vec::new());
            };
            let grants = service.grants();
            grants.confirm_now().await?;
            Ok(grants.admissions(issuer, jiff::Timestamp::now()))
        })
    }

    fn create_provisional(
        &self,
        person: ProvisionalPerson,
    ) -> Pin<Box<dyn Future<Output = Result<Uuid, ServiceError>> + Send + '_>> {
        Box::pin(async move {
            let Some(service) = &self.creator else {
                return Err(ServiceError::not_permitted(format!(
                    "this party source creates no PERSON at a first login of {}",
                    person.login_issuer
                )));
            };
            let created = Box::pin(service.create_provisional_person(person)).await?.0;
            // NOTE: our own design (#5771), the next lookup of this login reads the PERSON just created.
            if let Some(live) = &self.live {
                live.forget_all();
            }
            Ok(created)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use sqlx::postgres::PgPoolOptions;
    use uuid::Uuid;

    use super::LocalPartySource;
    use crate::error::ServiceError;
    use crate::storage::error::classify_storage;

    /// A bound committer's name read on a party pool that cannot open a
    /// connection answers `503`: no statement ran, so the caller may repeat
    /// the request. A resolver failure is no refused connect, and read on a
    /// raw pool checkout it answered `500` (#5109).
    #[tokio::test]
    async fn a_name_read_on_a_pool_that_cannot_connect_is_unavailable() {
        let pool = PgPoolOptions::new()
            .acquire_timeout(Duration::from_secs(5))
            .connect_lazy("postgres://ferroehr@ferroehr-database.invalid/ferroehr")
            .expect("a lazy pool");
        let error = LocalPartySource::new(pool, "local")
            .name(Uuid::nil())
            .await
            .expect_err("no connection can be opened");
        let shown = format!("{error:?}");
        assert!(
            matches!(classify_storage(error), ServiceError::Overloaded(_)),
            "a connect failure is a 503: {shown}"
        );
    }
}
