// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The intake of the access log: each entry written once, unchained, before
//! the response that reports its access (#5747, #5968).
//!
//! Each entry is written with every column the chain keeps, and one intake
//! row names the entries of the statement for the chainer.
//!
//! The writer supplies the row and shared parts of the entry's canonical
//! form, the content digest over the whole form, the columns the log derives
//! from the content and, when the entry is indexed, its ITI-81 index row, so
//! the chainer only computes the links
//! (`migrations/audit/0006_baseline_intake.sql`). The forms are written
//! straight from the entry, with no JSON value of it built (#5849). Each
//! derived column is read from the entry's ITS-JSON form at the path the
//! database's own derive reads (`audit.access_log_entry_derive`), and the
//! text is cast by the database as that function casts it, so a chained
//! record compares equal to its derivation, which the verifier checks. No
//! openEHR spec governs audit storage: our own design.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use openehr_rm::draft::access_log::access_log::access_log_entry::AccessLogEntry;
use openehr_rm::draft::access_log::invariants::check_entry;
use openehr_rm::v1_2::common::change_control::canonical_serializer_impl::canonical_object_without;
use sqlx::PgConnection;

use crate::access_log::shared_key::{SharedKey, SharedParts, SharedText};
use crate::access_log::store::AccessLogError;
use crate::access_log::stored_form;
use crate::access_log::stored_form::parts::Derived;
use crate::digest::{hex, sha256};
use crate::telemetry::stage::{self, Stage};
use gather::{Job, Known, QUEUE, gather};
use gathering::{GATHER_WINDOW_MAX, GATHER_WRITERS_MAX, Gathering};
/// The ITI-81 index row of an entry: what the search filters on and the
/// render policy its projection is written under.
#[derive(Debug, Clone)]
pub struct IndexRow {
    /// The DICOM `EventActionCode`.
    pub action: &'static str,
    /// The DICOM `EventOutcomeIndicator`.
    pub outcome: i16,
    /// The caller, when one is named.
    pub principal: Option<String>,
    /// The subject of care of the entry's EHR.
    pub patient_id: Option<String>,
    /// The object the access reached.
    pub resource_id: Option<String>,
    /// The request the access belongs to.
    pub request_id: Option<String>,
    /// The caller's network address.
    pub client_ip: Option<String>,
    /// The EHR of a classified access.
    pub ehr_id: Option<String>,
    /// The digest of the render policy.
    pub render_policy: Vec<u8>,
}

/// One ITI-81 search token of an indexed entry's projection, as
/// `audit.search_tokens_of` takes it (#7552); a fixed code keeps the
/// `'static` text it is written from.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct EntryToken {
    /// The ITI-81 parameter.
    pub parameter: &'static str,
    /// The system of the coding or identifier, when it names one.
    pub system: Option<std::borrow::Cow<'static, str>>,
    /// The code, the identifier value or the address.
    pub code: Option<std::borrow::Cow<'static, str>>,
    /// Whether the token belongs to the entry's shared set.
    pub shared: bool,
}

/// An entry as the intake keeps it.
#[derive(Debug)]
pub struct IntakeEntry {
    row: String,
    /// The shared part: its text, its digest as the statement binds it, and
    /// its digest in hexadecimal, which the facts digest and the writer's
    /// cache of stored parts name it by.
    shared: Option<Arc<SharedText>>,
    /// The SHA-256 of the entry's stored facts, as the statement binds it.
    content_digest: [u8; 32],
    derived: Derived,
    index: Option<IndexRow>,
    /// The search tokens of an indexed entry's projection, which the intake
    /// statement stores the ids of on the entry's row.
    tokens: Arc<[EntryToken]>,
    /// The members of a grouped entry, one per EHR it reached
    /// ([`crate::access_log::member`]), in the order served.
    members: Vec<IntakeMember>,
}

/// A member of a grouped entry as the intake writes it: the member and the
/// search tokens of its rendering, whose ids the statement keys its row by.
#[derive(Debug)]
pub struct IntakeMember {
    /// The member.
    pub member: crate::access_log::member::Member,
    /// The search tokens of the member's rendering, the shared ones first.
    pub tokens: Arc<[EntryToken]>,
}

/// `tokens` with the shared ones first, each part in its order, as an entry
/// keeps them, so its shared set is one slice.
#[must_use]
pub fn shared_first(mut tokens: Vec<EntryToken>) -> Arc<[EntryToken]> {
    tokens.sort_by_key(|token| !token.shared);
    Arc::from(tokens)
}

/// The search tokens of an entry that has none.
static NO_TOKENS: std::sync::LazyLock<Arc<[EntryToken]>> =
    std::sync::LazyLock::new(|| Arc::from(Vec::new()));

impl IntakeEntry {
    /// The entry with `members`, the members of its group, each with its
    /// search tokens, kept with the shared ones first.
    #[must_use]
    pub fn with_members(mut self, members: Vec<IntakeMember>) -> Self {
        self.members = members
            .into_iter()
            .map(|member| IntakeMember {
                tokens: if member.tokens.is_sorted_by_key(|token| !token.shared) {
                    member.tokens
                } else {
                    shared_first(member.tokens.to_vec())
                },
                member: member.member,
            })
            .collect();
        self
    }

    /// The members of the entry's group, in the order served.
    #[must_use]
    pub fn members(&self) -> &[IntakeMember] {
        &self.members
    }

    /// The uid of the entry, which its members name their group by.
    #[must_use]
    pub fn uid(&self) -> Option<uuid::Uuid> {
        self.derived
            .uid
            .as_deref()
            .and_then(|uid| uuid::Uuid::parse_str(uid).ok())
    }

    /// The entry with the search tokens `tokens` of its projection, kept
    /// with the shared ones first, each part in its order.
    #[must_use]
    pub fn with_tokens(mut self, tokens: impl Into<Arc<[EntryToken]>>) -> Self {
        let tokens = tokens.into();
        self.tokens = if tokens.is_sorted_by_key(|token| !token.shared) {
            tokens
        } else {
            shared_first(tokens.to_vec())
        };
        self
    }

    /// The key the writer keeps the search tokens of this entry by: the
    /// SHA-256 of its render policy's digest, its row part and its shared
    /// part, each after its length, which hold all its tokens depend on.
    #[must_use]
    pub fn token_key(&self) -> [u8; 32] {
        use sha2::Digest as _;
        let policy = self
            .index
            .as_ref()
            .map_or(&[][..], |index| index.render_policy.as_slice());
        let shared = self
            .shared
            .as_ref()
            .map_or(&b"-"[..], |shared| shared.hex.as_bytes());
        let mut hasher = sha2::Sha256::new();
        for part in [policy, self.row.as_bytes(), shared] {
            hasher.update(u64::try_from(part.len()).unwrap_or(u64::MAX).to_be_bytes());
            hasher.update(part);
        }
        hasher.finalize().into()
    }

    /// `entry` as the intake keeps it, with `index` when it is indexed.
    ///
    /// The entry is checked against the draft's invariants: an entry that
    /// breaks one is never written.
    ///
    /// # Errors
    /// [`AccessLogError::Canonical`] when the entry has no canonical form,
    /// and [`AccessLogError::Invalid`] when it breaks an invariant.
    pub fn of(entry: &mut AccessLogEntry, index: Option<IndexRow>) -> Result<Self, AccessLogError> {
        check_entry(entry)?;
        Self::stored(entry, index)
    }

    /// `entry` as the intake keeps it, with `index` when it is indexed, its
    /// shared part the one `parts` holds for `key`, the key of the event the
    /// entry records, and its row written from its typed members (#7103).
    ///
    /// The entry is checked against the draft's invariants, as [`Self::of`]
    /// checks it.
    ///
    /// # Errors
    /// As [`Self::of`], and the errors of [`SharedParts::of`].
    pub fn keyed(
        entry: &mut AccessLogEntry,
        index: Option<IndexRow>,
        key: &SharedKey,
        parts: &SharedParts,
    ) -> Result<Self, AccessLogError> {
        check_entry(entry)?;
        let (row, shared, derived) = {
            let _form = stage::enter(Stage::Form);
            let shared = parts.of(key)?;
            let row = stored_form::parts::row::row_part(entry, &index_columns(index.as_ref()))
                .map_err(AccessLogError::Canonical)?;
            (row, shared, Derived::of_entry(entry))
        };
        Self::digested(row, shared, derived, index)
    }

    /// The stored parts of `entry`, written straight from it (#5849).
    fn stored(entry: &AccessLogEntry, index: Option<IndexRow>) -> Result<Self, AccessLogError> {
        let (row, shared, derived) = {
            let _form = stage::enter(Stage::Form);
            let whole = canonical_object_without(entry, &[]).map_err(AccessLogError::Canonical)?;
            let cut = stored_form::parts::Cut::of(&whole).map_err(AccessLogError::Canonical)?;
            let (row, shared) = cut
                .parts(Some(&index_columns(index.as_ref())))
                .map_err(AccessLogError::Canonical)?;
            (row, shared, Derived::of_entry(entry))
        };
        let shared = shared.map(|text| {
            let digest = sha256(&text);
            Arc::new(SharedText {
                hex: hex(&digest),
                text,
                digest,
            })
        });
        Self::digested(row, shared, derived, index)
    }

    /// The entry of `row`, `shared`, the columns `derived` and `index`, with
    /// the digest of its stored facts.
    fn digested(
        row: String,
        shared: Option<Arc<SharedText>>,
        derived: Derived,
        index: Option<IndexRow>,
    ) -> Result<Self, AccessLogError> {
        let _digest = stage::enter(Stage::Digest);
        let columns = row_columns(&derived, index.as_ref())?;
        let digest = stored_form::parts::facts::facts_digest(
            stored_form::parts::facts::FORM,
            &row,
            shared.as_ref().map(|shared| shared.hex.as_str()),
            &columns,
        )
        .map_err(AccessLogError::Canonical)?;
        Ok(Self {
            content_digest: digest,
            row,
            shared,
            derived,
            index,
            tokens: Arc::clone(&NO_TOKENS),
            members: Vec::new(),
        })
    }
}

/// The index columns of the index row `index` that give back a member of an
/// entry's row part.
fn index_columns(index: Option<&IndexRow>) -> stored_form::parts::index::IndexColumns<'_> {
    stored_form::parts::index::IndexColumns {
        request_id: index.and_then(|index| index.request_id.as_deref()),
        resource_id: index.and_then(|index| index.resource_id.as_deref()),
    }
}

/// The columns a reader joins the stored parts of an entry with, as the
/// database keeps them from `derived` and `index`.
fn row_columns<'d>(
    derived: &'d Derived,
    index: Option<&'d IndexRow>,
) -> Result<stored_form::parts::assemble::RowColumns<'d>, AccessLogError> {
    let unreadable =
        |what: &'static str| AccessLogError::Canonical(serde::ser::Error::custom(what));
    Ok(stored_form::parts::assemble::RowColumns {
        record_type: derived
            .record_type
            .as_deref()
            .ok_or_else(|| unreadable("an entry names its class"))?,
        uid: derived
            .uid
            .as_deref()
            .and_then(|uid| uuid::Uuid::parse_str(uid).ok())
            .ok_or_else(|| unreadable("an entry's uid is a UUID"))?,
        time_recorded: derived
            .time_recorded
            .as_deref()
            .and_then(|at| at.parse().ok())
            .ok_or_else(|| unreadable("an entry's time_recorded is an instant"))?,
        ehr_id: derived.ehr_id.as_deref().and_then(stored_form::column_uuid),
        index: stored_form::parts::index::IndexColumns {
            request_id: index.and_then(|index| index.request_id.as_deref()),
            resource_id: index.and_then(|index| index.resource_id.as_deref()),
        },
    })
}

#[cfg(test)]
impl IntakeEntry {
    /// The row part and the shared part `entry` is stored as with `index`.
    pub(crate) fn parts_of(
        entry: &AccessLogEntry,
        index: IndexRow,
    ) -> Result<(String, Option<String>), AccessLogError> {
        let stored = Self::stored(entry, Some(index))?;
        let shared = stored.shared.as_ref().map(|shared| shared.text.clone());
        Ok((stored.row, shared))
    }

    /// The canonical form a reader joins back from `entry`'s stored parts
    /// and columns, stored with `index`.
    pub(crate) fn read_back(
        entry: &AccessLogEntry,
        index: IndexRow,
    ) -> Result<String, AccessLogError> {
        let stored = Self::stored(entry, Some(index))?;
        let columns = row_columns(&stored.derived, stored.index.as_ref())?;
        let shared = stored.shared.as_ref().map(|shared| shared.text.as_str());
        stored_form::parts::assemble::whole(&stored.row, shared, &columns)
            .map_err(AccessLogError::Canonical)
    }
}

/// The intake rows of a batch as [`PLAIN`] reads them, borrowed from the
/// entries: the [`TEXTS`] text columns of every entry in one array, entry
/// after entry, and the outcome and render policy of each in one array each,
/// so each array's framing is paid once a batch, not once a column (#6862).
/// The render policy digest, the shared-part digest and the content digest of
/// each entry go as their bytes in one array, [`BYTES`] a row, not as
/// hexadecimal text (#7079), with each id column in its canonical UUID form
/// as its 16 bytes in place of its text, and the record type as one letter
/// (#7552).
#[derive(Debug, Default)]
struct Columns<'e> {
    texts: Vec<Option<&'e str>>,
    outcomes: Vec<Option<i16>>,
    bytes: Vec<Option<Vec<u8>>>,
    members: Members<'e>,
}

/// The members of a batch as the statement reads them, `$9` to `$13`: the
/// group's uid, the EHR, the lookup flag and the content digest of each in an
/// array each, and its subject, namespace and known token ids, three texts a
/// member, in one array (#7667).
#[derive(Debug, Default)]
pub(crate) struct Members<'e> {
    groups: Vec<uuid::Uuid>,
    ehrs: Vec<uuid::Uuid>,
    texts: Vec<Option<&'e str>>,
    failed: Vec<bool>,
    digests: Vec<Vec<u8>>,
}

impl<'e> Members<'e> {
    /// Adds the members of `entry`, each with `known`, the ids of its search
    /// tokens the writers learned.
    fn push(&mut self, entry: &'e IntakeEntry, known: &'e [Option<String>]) {
        let Some(group) = entry.uid() else {
            return;
        };
        for (member, known) in entry.members.iter().zip(known) {
            let member = &member.member;
            self.groups.push(group);
            self.ehrs.push(member.ehr_id);
            self.texts.extend([
                member.subject.as_deref(),
                member.namespace.as_deref(),
                known.as_deref(),
            ]);
            self.failed.push(member.lookup_failed);
            self.digests.push(member.digest(group).to_vec());
        }
    }

    /// The members with their texts owned, which outlive the entries they
    /// were read from.
    pub(crate) fn owned(self) -> OwnedMembers {
        OwnedMembers {
            groups: self.groups,
            ehrs: self.ehrs,
            texts: self.texts.into_iter().map(|text| text.map(str::to_owned)).collect(),
            failed: self.failed,
            digests: self.digests,
        }
    }

    /// `query` with the members bound as `$9` to `$13`.
    fn bound<Q: MemberBinding<'e>>(self, query: Q) -> Q {
        query
            .bind_uuids(self.groups)
            .bind_uuids(self.ehrs)
            .bind_texts(self.texts)
            .bind_flags(self.failed)
            .bind_bytes(self.digests)
    }
}

/// [`Members`] with owned texts, as a guarded write binds them.
#[derive(Debug, Default)]
pub(crate) struct OwnedMembers {
    pub(crate) groups: Vec<uuid::Uuid>,
    pub(crate) ehrs: Vec<uuid::Uuid>,
    pub(crate) texts: Vec<Option<String>>,
    pub(crate) failed: Vec<bool>,
    pub(crate) digests: Vec<Vec<u8>>,
}

/// A statement the members of a batch bind to, typed or not.
pub(crate) trait MemberBinding<'e>: Sized {
    /// Binds `values`.
    fn bind_uuids(self, values: Vec<uuid::Uuid>) -> Self;
    /// Binds `values`.
    fn bind_texts(self, values: Vec<Option<&'e str>>) -> Self;
    /// Binds `values`.
    fn bind_flags(self, values: Vec<bool>) -> Self;
    /// Binds `values`.
    fn bind_bytes(self, values: Vec<Vec<u8>>) -> Self;
}

impl<'e, O> MemberBinding<'e>
    for sqlx::query::QueryAs<'e, sqlx::Postgres, O, sqlx::postgres::PgArguments>
{
    fn bind_uuids(self, values: Vec<uuid::Uuid>) -> Self {
        self.bind(values)
    }
    fn bind_texts(self, values: Vec<Option<&'e str>>) -> Self {
        self.bind(values)
    }
    fn bind_flags(self, values: Vec<bool>) -> Self {
        self.bind(values)
    }
    fn bind_bytes(self, values: Vec<Vec<u8>>) -> Self {
        self.bind(values)
    }
}

impl<'e> MemberBinding<'e> for sqlx::query::Query<'e, sqlx::Postgres, sqlx::postgres::PgArguments> {
    fn bind_uuids(self, values: Vec<uuid::Uuid>) -> Self {
        self.bind(values)
    }
    fn bind_texts(self, values: Vec<Option<&'e str>>) -> Self {
        self.bind(values)
    }
    fn bind_flags(self, values: Vec<bool>) -> Self {
        self.bind(values)
    }
    fn bind_bytes(self, values: Vec<Vec<u8>>) -> Self {
        self.bind(values)
    }
}

/// The text columns of one entry in [`Columns::texts`].
const TEXTS: usize = 19;

/// The byte columns of one entry in [`Columns::bytes`].
const BYTES: usize = 8;

/// `text` as the intake sends it: its 16 bytes when it is a UUID in its
/// canonical lower-case form, which the statement writes back as that text,
/// and else the text itself.
fn packed(text: Option<&str>) -> (Option<&str>, Option<Vec<u8>>) {
    match text.and_then(stored_form::column_uuid) {
        Some(id) => (None, Some(id.as_bytes().to_vec())),
        None => (text, None),
    }
}

impl<'e> Columns<'e> {
    /// `query` with the rows bound as its first three parameters, in the
    /// order the insert reads them.
    fn bound<O>(
        self,
        query: sqlx::query::QueryAs<'e, sqlx::Postgres, O, sqlx::postgres::PgArguments>,
    ) -> sqlx::query::QueryAs<'e, sqlx::Postgres, O, sqlx::postgres::PgArguments> {
        query.bind(self.texts).bind(self.outcomes).bind(self.bytes)
    }

    /// Adds `entry`'s row, with `known`, the ids of its search tokens the
    /// writers learned, as the text of an `integer[]`.
    fn push(&mut self, entry: &'e IntakeEntry, known: Option<&'e str>) {
        let derived = &entry.derived;
        let index = entry.index.as_ref();
        let (uid, uid_bytes) = packed(derived.uid.as_deref());
        let (ehr, ehr_bytes) = packed(derived.ehr_id.as_deref());
        let (party, party_bytes) = packed(derived.party_id.as_deref());
        let (request, request_bytes) = packed(index.and_then(|index| index.request_id.as_deref()));
        let (classified, classified_bytes) =
            packed(index.and_then(|index| index.ehr_id.as_deref()));
        let record_type = match derived.record_type.as_deref() {
            Some("ACCESS_LOG_ENTRY") => Some("E"),
            Some("ACCESS_LOG_TOMBSTONE") => Some("T"),
            other => other,
        };
        let texts: [Option<&'e str>; TEXTS] = [
            record_type,
            uid,
            derived.time_recorded.as_deref(),
            Some(&entry.row),
            ehr,
            party,
            derived.retain_until.as_deref(),
            derived.action_terminology.as_deref(),
            derived.action_code.as_deref(),
            derived.result_terminology.as_deref(),
            derived.result_code.as_deref(),
            index.map(|index| index.action),
            index.and_then(|index| index.principal.as_deref()),
            index.and_then(|index| index.patient_id.as_deref()),
            index.and_then(|index| index.resource_id.as_deref()),
            request,
            index.and_then(|index| index.client_ip.as_deref()),
            classified,
            known,
        ];
        self.texts.extend(texts);
        self.outcomes.push(index.map(|index| index.outcome));
        let bytes: [Option<Vec<u8>>; BYTES] = [
            index.map(|index| index.render_policy.clone()),
            entry.shared.as_ref().map(|shared| shared.digest.to_vec()),
            Some(entry.content_digest.to_vec()),
            uid_bytes,
            ehr_bytes,
            party_bytes,
            request_bytes,
            classified_bytes,
        ];
        self.bytes.extend(bytes);
    }
}

/// The intake's common table expressions with `$tokens`, those that resolve
/// the batch's search tokens into `tok (record, tokens)`, and `$gate` closing
/// the entries' and the tokens' sources: empty, or the condition a statement
/// that writes beside them holds them to.
macro_rules! intake_ctes {
    ($tokens:expr, $gate:expr) => {
        concat!(
            "own_xid AS MATERIALIZED (SELECT pg_catalog.pg_current_xact_id() AS taken), \
     u AS MATERIALIZED ( \
       SELECT CASE t.v[1] WHEN 'E' THEN 'ACCESS_LOG_ENTRY' WHEN 'T' THEN 'ACCESS_LOG_TOMBSTONE' \
                   ELSE t.v[1] END AS c1, \
              coalesce(t.v[2], encode(b.v[4], 'hex')::uuid::text) AS c2, t.v[3] AS c3, \
              t.v[4] AS c4, b.v[2] AS c5, b.v[3] AS c6, \
              coalesce(t.v[5], encode(b.v[5], 'hex')::uuid::text) AS c7, \
              coalesce(t.v[6], encode(b.v[6], 'hex')::uuid::text) AS c8, \
              t.v[7] AS c9, t.v[8] AS c10, t.v[9] AS c11, \
              t.v[10] AS c12, t.v[11] AS c13, t.v[12] AS c14, o.v AS c15, t.v[13] AS c16, \
              t.v[14] AS c17, t.v[15] AS c18, \
              coalesce(t.v[16], encode(b.v[7], 'hex')::uuid::text) AS c19, t.v[17] AS c20, \
              coalesce(t.v[18], encode(b.v[8], 'hex')::uuid::text) AS c21, \
              t.v[19]::integer[] AS c22, b.v[1] AS c23, o.n \
         FROM unnest($2::smallint[]) WITH ORDINALITY AS o (v, n) \
         LEFT JOIN (SELECT (x.i - 1) / 19 + 1 AS n, array_agg(x.v ORDER BY x.i) AS v \
                      FROM unnest($1::text[]) WITH ORDINALITY AS x (v, i) GROUP BY 1) t \
                ON t.n = o.n \
         LEFT JOIN (SELECT (y.i - 1) / 8 + 1 AS n, array_agg(y.v ORDER BY y.i) AS v \
                      FROM unnest($3::bytea[]) WITH ORDINALITY AS y (v, i) GROUP BY 1) b \
                ON b.n = o.n",
            $gate,
            "), \
     mm AS MATERIALIZED ( \
       SELECT m.k, m.grp, m.ehr, t.v[1] AS subject, t.v[2] AS ns, t.v[3]::integer[] AS known, \
              m.failed, m.digest \
         FROM unnest($9::uuid[], $10::uuid[], $12::boolean[], $13::bytea[]) \
              WITH ORDINALITY AS m (grp, ehr, failed, digest, k) \
         LEFT JOIN (SELECT (y.i - 1) / 3 + 1 AS k, array_agg(y.v ORDER BY y.i) AS v \
                      FROM unnest($11::text[]) WITH ORDINALITY AS y (v, i) GROUP BY 1) t \
                ON t.k = m.k), \
     lk AS MATERIALIZED ( \
       SELECT pg_catalog.pg_advisory_xact_lock_shared(pg_catalog.hashtext('audit.audit_search_token'), 0) \
        WHERE cardinality($7::text[]) > 0 OR EXISTS (SELECT FROM u WHERE u.c22 IS NOT NULL) \
           OR EXISTS (SELECT FROM mm WHERE mm.known IS NOT NULL)), \
     tin AS ( \
       SELECT z.v[2]::integer AS rec, z.v[3] AS parameter, z.v[4] AS system, z.v[5] AS code, \
              z.v[6]::boolean AS shared, z.v[1]::bigint AS entry, z.k, \
              audit.search_token_digest(z.v[3], z.v[4], z.v[5]) AS digest \
         FROM (SELECT (x.i - 1) / 6 AS k, array_agg(x.v ORDER BY x.i) AS v \
                 FROM unnest($7::text[]) WITH ORDINALITY AS x (v, i) GROUP BY 1) z",
            $gate,
            "), ",
            $tokens,
            "     tg AS MATERIALIZED ( \
       SELECT x.generation FROM audit.audit_search_token_generation x CROSS JOIN lk \
        WHERE x.singleton FOR SHARE OF x), \
     gcheck AS MATERIALIZED ( \
       SELECT CASE WHEN (EXISTS (SELECT FROM u WHERE u.c22 IS NOT NULL) \
                         OR EXISTS (SELECT FROM mm WHERE mm.known IS NOT NULL)) \
                        AND (SELECT tg.generation FROM tg) IS DISTINCT FROM $8::bigint \
                   THEN audit.access_log_intake_unknown('search token generation', \
                            $8::bigint::text, false) END AS refused), \
     etok AS ( \
       SELECT a.record, array_agg(a.id ORDER BY a.id) AS tokens \
         FROM (SELECT ue.record, x.id \
                 FROM (SELECT DISTINCT i.entry AS record, i.rec AS unit FROM tin i) ue \
                 JOIN tok ON tok.record = ue.unit CROSS JOIN unnest(tok.tokens) AS x(id) \
               UNION ALL \
               SELECT u.n, k.id FROM u CROSS JOIN unnest(u.c22) AS k(id) \
               UNION ALL \
               SELECT cardinality($2::smallint[]) + mm.k, k.id \
                 FROM mm CROSS JOIN unnest(mm.known) AS k(id)) a \
        GROUP BY a.record), \
     held_parts AS ( \
       SELECT s.digest, s.retain_until FROM audit.access_log_shared s \
        WHERE s.digest IN (SELECT DISTINCT u.c5 FROM u WHERE u.c5 IS NOT NULL)), \
     needed AS ( \
       SELECT u.c5 AS digest, \
              greatest(max(coalesce(u.c9::date, 'infinity'::date)), current_date) AS until \
         FROM u WHERE u.c5 IS NOT NULL GROUP BY u.c5), \
     batch AS (SELECT b.digest, b.content \
                 FROM unnest($5::bytea[], $6::text[]) AS b(digest, content)), \
     carried AS ( \
       INSERT INTO audit.access_log_shared (digest, content, retain_until) \
       SELECT b.digest, b.content, n.until FROM batch b JOIN needed n ON n.digest = b.digest \
        ORDER BY b.digest \
       ON CONFLICT (digest) DO UPDATE SET retain_until = excluded.retain_until \
        WHERE audit.access_log_shared.retain_until < excluded.retain_until \
       RETURNING digest), \
     kept AS ( \
       UPDATE audit.access_log_shared s SET retain_until = n.until \
         FROM needed n JOIN held_parts h ON h.digest = n.digest \
        WHERE s.digest = n.digest AND s.retain_until < n.until \
          AND n.digest NOT IN (SELECT b.digest FROM batch b) \
       RETURNING s.digest), \
     coding AS ( \
       INSERT INTO audit.access_log_coding (key, action_terminology, action_code, \
         result_terminology, result_code) \
       SELECT DISTINCT audit.access_log_coding_key(u.c10, u.c11, u.c12, u.c13), \
              u.c10, u.c11, u.c12, u.c13 \
         FROM u WHERE num_nonnulls(u.c10, u.c11, u.c12, u.c13) > 0 ORDER BY 1 \
       ON CONFLICT (key) DO NOTHING), \
     written AS ( \
       INSERT INTO audit.access_log_entry (uid, time_recorded, content, shared, \
         content_digest, ehr_id, party_id, retain_until, coding, event_action, event_outcome, \
         principal, patient_id, resource_id, request_id, client_ip, classified, \
         render_policy_id, search_tokens) \
       SELECT u.c2::uuid, u.c3::timestamptz, u.c4, \
              CASE WHEN u.c5 IS NOT NULL \
                        AND inbatch.digest IS NULL \
                        AND (held.digest IS NULL \
                             OR (held.retain_until < need.until AND raised.digest IS NULL \
                                 AND audit.access_log_intake_part_gone(encode(u.c5, 'hex')))) \
                   THEN audit.access_log_intake_unknown('shared part', encode(u.c5, 'hex'), \
                            held.digest IS NOT NULL) \
                   ELSE u.c5 END, \
              u.c6, audit.access_log_canonical_uuid(u.c7), u.c8, u.c9::date, \
              audit.access_log_coding_key(u.c10, u.c11, u.c12, u.c13), \
              u.c14, u.c15, u.c16, u.c17, u.c18, u.c19, u.c20, \
              CASE WHEN u.c21 IS NULL THEN false \
                   WHEN audit.access_log_canonical_uuid(u.c21) \
                        IS NOT DISTINCT FROM audit.access_log_canonical_uuid(u.c7) THEN true \
                   ELSE audit.access_log_intake_classified_elsewhere() END, \
              CASE WHEN u.c23 IS NOT NULL AND policy.digest IS NULL \
                   THEN octet_length(audit.access_log_intake_unknown( \
                            'render policy', encode(u.c23, 'hex'), false)) \
                   ELSE policy.id END, \
              CASE WHEN u.c23 IS NOT NULL THEN coalesce(etok.tokens, '{}') END \
         FROM own_xid CROSS JOIN gcheck CROSS JOIN u \
         LEFT JOIN etok ON etok.record = u.n \
         LEFT JOIN held_parts held ON held.digest = u.c5 \
         LEFT JOIN batch inbatch ON inbatch.digest = u.c5 \
         LEFT JOIN needed need ON need.digest = u.c5 \
         LEFT JOIN kept raised ON raised.digest = u.c5 \
         LEFT JOIN audit.audit_render_policy policy ON policy.digest = u.c23 \
        ORDER BY u.n \
       RETURNING id, uid, render_policy_id, request_id, resource_id, principal, party_id), \
     hold AS ( \
       INSERT INTO audit.access_log_hold (entry_id, reserved_by) \
       SELECT w.id, $4::uuid FROM written w WHERE $4::uuid IS NOT NULL ORDER BY w.id), \
     member AS ( \
       INSERT INTO audit.access_log_member (entry_id, ehr_id, subject, subject_namespace, \
         lookup_failed, content_digest, search_keys) \
       SELECT w.id, mm.ehr, mm.subject, mm.ns, mm.failed, mm.digest, \
              CASE WHEN w.render_policy_id IS NOT NULL \
                   THEN audit.record_keys(coalesce(et.tokens, '{}'), w.request_id, w.resource_id, \
                                          w.principal, w.party_id) END \
         FROM own_xid CROSS JOIN mm JOIN written w ON w.uid = mm.grp \
         LEFT JOIN etok et ON et.record = cardinality($2::smallint[]) + mm.k \
        ORDER BY mm.k)"
        )
    };
}

/// The intake statement with `$tokens` ([`intake_ctes`]), which answers each
/// token unit's ids and the generation they were read in.
macro_rules! intake_statement {
    ($tokens:expr) => {
        concat!(
            "WITH ",
            intake_ctes!($tokens, ""),
            " SELECT t.record, t.tokens, (SELECT tg.generation FROM tg) FROM tok t \
             ORDER BY t.record"
        )
    };
}

/// The token CTEs of the intake on `PostgreSQL` 19 ([`PLAIN`]).
macro_rules! tokens_19 {
    () => {
        "tstored AS ( \
       INSERT INTO audit.audit_search_token (parameter, system, code, digest) \
       SELECT DISTINCT ON (t.digest) t.parameter, t.system, t.code, t.digest \
         FROM tin t CROSS JOIN lk ORDER BY t.digest \
       ON CONFLICT (digest) DO SELECT RETURNING id, digest), \
     tper AS ( \
       SELECT i.rec, array_agg(s.id ORDER BY s.id) FILTER (WHERE i.shared) AS shared_ids, \
              array_agg(s.id ORDER BY s.id) FILTER (WHERE NOT i.shared) AS own_ids \
         FROM tin i JOIN tstored s ON s.digest = i.digest GROUP BY i.rec), \
     tsets AS ( \
       INSERT INTO audit.audit_search_set (tokens, digest) \
       SELECT DISTINCT p.shared_ids, audit.search_set_digest(p.shared_ids) \
         FROM tper p WHERE p.shared_ids IS NOT NULL ORDER BY 1 \
       ON CONFLICT (tokens) DO SELECT RETURNING id, audit_search_set.tokens AS set_tokens), \
     tok AS ( \
       SELECT p.rec AS record, \
              CASE WHEN p.shared_ids IS NULL THEN coalesce(p.own_ids, '{}'::integer[]) \
                   ELSE ARRAY[-s.id] || coalesce(p.own_ids, '{}'::integer[]) END AS tokens \
         FROM tper p LEFT JOIN tsets s ON s.set_tokens = p.shared_ids), "
    };
}

/// The token CTEs of the intake on `PostgreSQL` 18 ([`PLAIN_18`]).
macro_rules! tokens_18 {
    () => {
        "tok AS MATERIALIZED ( \
       SELECT t.record, t.tokens::integer[] AS tokens \
         FROM (SELECT array_agg(i.rec ORDER BY i.entry, i.k) AS rec, \
                      array_agg(i.parameter ORDER BY i.entry, i.k) AS parameter, \
                      array_agg(i.system ORDER BY i.entry, i.k) AS system, \
                      array_agg(i.code ORDER BY i.entry, i.k) AS code, \
                      array_agg(i.shared ORDER BY i.entry, i.k) AS shared, max(i.rec) AS units \
                 FROM tin i HAVING count(*) > 0) a \
        CROSS JOIN LATERAL audit.search_tokens_of(a.rec, a.parameter, a.system, a.code, a.shared, \
                                                  a.units) t), "
    };
}

/// The write of a batch, its entries' rows and shared parts in one statement.
///
/// Its shared parts (`$5`, `$6`) stored or raised, each entry's render
/// policy, shared-part and content digests and id columns as bytes in `$3`, its
/// rows, and a hold of each under `$4` when it names a reservation (#6242).
/// A part or policy the store does not hold, or a part removed while it was
/// raised, is refused. An indexed entry's search tokens, its learned ids in
/// its row and the text of the others in `$7`, six a token, are
/// resolved into its `search_tokens` under the writers' shared hold on the
/// tokens, each token and set stored or found by `ON CONFLICT DO SELECT`
/// (`PostgreSQL` 19, `INSERT`), so it nests no statement (#7552). Each
/// entry's columns are gathered by `unnest`, so the cost grows with the
/// entries alone (#7154).
pub const PLAIN: &str = intake_statement!(tokens_19!());

/// [`PLAIN`] on `PostgreSQL` 18, which has no `ON CONFLICT DO SELECT`: the
/// tokens are resolved by `audit.search_tokens_of`, called only when the
/// batch carries a token.
pub const PLAIN_18: &str = intake_statement!(tokens_18!());

/// Write `entries`, checked and with no index, into the intake on `conn` in
/// one statement, with no shared part stored before and no token id known:
/// the audit domain's own records (#5762).
///
/// # Errors
/// As [`IntakeEntry::of`] and [`take_in`].
pub async fn take_in_unindexed(
    conn: &mut PgConnection,
    entries: &mut [AccessLogEntry],
) -> Result<(), AccessLogError> {
    let intake = entries
        .iter_mut()
        .map(|entry| IntakeEntry::of(entry, None))
        .collect::<Result<Vec<_>, _>>()?;
    take_in(
        conn,
        &intake,
        None,
        &BTreeSet::new(),
        &tokens::KnownTokens::default(),
    )
    .await
}

/// Write `entries` into the intake on `conn`, in their order, in one
/// statement ([`PLAIN`]).
///
/// The shared parts they name go in with them, but for those whose digest
/// `stored` names, which the store already keeps for at least as long as the
/// entries need: the statement still raises a part's `retain_until` when an
/// entry outlives it, and refuses an entry whose part the store does not hold
/// or whose part it had to raise and found removed. They are held under
/// `reserved_by` when it names a reservation (#5762). Their search tokens go
/// as the ids `known` holds, and as text otherwise, which the statement
/// resolves and `known` then learns (#7552). On a connection outside a
/// transaction the statement commits on its own.
///
/// # Errors
/// The store errors when the statement fails.
pub async fn take_in(
    conn: &mut PgConnection,
    entries: &[IntakeEntry],
    reserved_by: Option<uuid::Uuid>,
    stored: &BTreeSet<&str>,
    known: &tokens::KnownTokens,
) -> Result<(), AccessLogError> {
    if entries.is_empty() {
        return Ok(());
    }
    let mut batch = known.batch(entries)?;
    let known_ids = std::mem::take(&mut batch.known);
    let (mut columns, keys, texts) = columns_of(entries, &known_ids, stored);
    let members = std::mem::take(&mut columns.members);
    let statement = match crate::db::server_version::FindOrStore::of(conn) {
        crate::db::server_version::FindOrStore::DoSelect => PLAIN,
        crate::db::server_version::FindOrStore::InsertThenRead => PLAIN_18,
    };
    let (query, units) = batch.bound(
        columns
            .bound(sqlx::query_as(statement))
            .bind(reserved_by)
            .bind(keys)
            .bind(texts),
    );
    let query = members.bound(query);
    let resolved: Vec<(i32, Vec<i32>, Option<i64>)> = query.fetch_all(&mut *conn).await?;
    known.learn(&units, &resolved);
    Ok(())
}

/// The columns of `entries`, each with the ids `known_ids` names, and the
/// shared parts they name but for those `stored` names, as digests and texts.
fn columns_of<'e>(
    entries: &'e [IntakeEntry],
    known_ids: &'e [Option<String>],
    stored: &BTreeSet<&str>,
) -> (Columns<'e>, Vec<&'e [u8]>, Vec<&'e str>) {
    // NOTE: our own design (#5881), the shared parts go in ordered by digest, so
    // concurrent statements that share some take their row locks in one order.
    let mut shared = BTreeMap::new();
    let mut columns = Columns::default();
    let (entry_ids, mut member_ids) = known_ids.split_at(entries.len().min(known_ids.len()));
    for (entry, ids) in entries.iter().zip(entry_ids) {
        if let Some(part) = &entry.shared
            && !stored.contains(part.hex.as_str())
        {
            shared.insert(part.digest.as_slice(), part.text.as_str());
        }
        columns.push(entry, ids.as_deref());
        let (own, rest) = member_ids.split_at(entry.members.len().min(member_ids.len()));
        columns.members.push(entry, own);
        member_ids = rest;
    }
    let (keys, texts) = shared.into_iter().unzip();
    (columns, keys, texts)
}

/// The gathered intake write (#5770).
///
/// Requests hand their entries to one writer, which writes every entry
/// waiting when its previous write returned in one statement that commits on
/// its own, and answers each request once that commit is durable. Under load one commit, and one flush of the
/// write-ahead log, serves many requests; alone, a request waits for its own
/// statement only. A request whose entries span more than one EHR goes to a
/// writer of its own, so no request of one EHR waits behind a population
/// batch (#7658). No specification governs it: our own design.
#[derive(Debug, Clone)]
pub struct GroupWriter {
    jobs: tokio::sync::mpsc::Sender<Job>,
    population: tokio::sync::mpsc::Sender<Job>,
    known: Arc<Known>,
}

impl GroupWriter {
    /// Spawn the writers over `pool` on the running runtime, as many as
    /// `[audit.store]` keeps by default, writing what waits at once.
    #[must_use]
    pub fn spawn(pool: &sqlx::PgPool) -> Self {
        Self::spawn_gathering(pool, Gathering::default())
    }

    /// The writers over `pool` that `gathering` sets, the window at most
    /// [`GATHER_WINDOW_MAX`] and between one and [`GATHER_WRITERS_MAX`]
    /// writers, and the one writer of population requests beside them.
    #[must_use]
    pub fn spawn_gathering(pool: &sqlx::PgPool, gathering: Gathering) -> Self {
        let window = gathering.window.min(GATHER_WINDOW_MAX);
        let writers = gathering.writers.clamp(1, GATHER_WRITERS_MAX);
        let (jobs, queue) = tokio::sync::mpsc::channel(QUEUE);
        let (population, apart) = tokio::sync::mpsc::channel(QUEUE);
        let known = Arc::new(Known::default());
        for (queue, count) in [(queue, writers), (apart, 1)] {
            let queue = Arc::new(tokio::sync::Mutex::new(queue));
            for _ in 0..count {
                let (pool, queue, known) = (pool.clone(), Arc::clone(&queue), Arc::clone(&known));
                tokio::spawn(gather(pool, queue, known, window));
            }
        }
        Self {
            jobs,
            population,
            known,
        }
    }

    /// Write `entries`, held under `reserved_by`, on `conn`, which holds no
    /// transaction, in one statement that commits on its own (#6244).
    ///
    /// It knows what the gathered writers learned the store holds, so it
    /// sends no shared part the store keeps, as they do, and teaches them
    /// what its committed statement stored (`gather::write_known`).
    ///
    /// # Errors
    /// The store errors when the statement fails.
    pub async fn write_on(
        &self,
        conn: &mut PgConnection,
        entries: &[IntakeEntry],
        reserved_by: Option<uuid::Uuid>,
    ) -> Result<(), AccessLogError> {
        if entries.is_empty() {
            return Ok(());
        }
        gather::write_known(conn, &self.known, entries, reserved_by).await
    }

    /// Write `entries` durably in the next gathered statement, of the
    /// population writer when they span more than one EHR. The current
    /// request gives back the connections it keeps before it waits for the
    /// writers.
    ///
    /// # Errors
    /// [`AccessLogError::Gathered`] when the gathered write fails or the
    /// writer stopped.
    pub async fn write(&self, entries: Vec<IntakeEntry>) -> Result<(), AccessLogError> {
        if entries.is_empty() {
            return Ok(());
        }
        let jobs = if gather::spans_ehrs(&entries) {
            &self.population
        } else {
            &self.jobs
        };
        let (done, answer) = tokio::sync::oneshot::channel();
        // NOTE: our own design (#6008), the writers take connections of the pool this request may
        // keep one of, so the request gives back what it keeps before it waits for them.
        crate::db::acquire::handoff(async {
            jobs.send(Job { entries, done })
                .await
                .map_err(|_stopped| AccessLogError::Gathered(None))?;
            match answer.await {
                Ok(Ok(())) => Ok(()),
                Ok(Err(failed)) => Err(AccessLogError::Gathered(Some(failed))),
                Err(_) => Err(AccessLogError::Gathered(None)),
            }
        })
        .await
    }
}

pub mod beside;
mod gather;
pub mod gathering;
pub mod tokens;

#[cfg(test)]
mod tests;
