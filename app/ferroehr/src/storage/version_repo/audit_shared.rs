// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The shared part of a commit audit (#6395): the members no record subject
//! can be named by, stored once per distinct content in
//! `commit_audit_shared`, and the ids of the parts this process has seen.
//!
//! A commit whose part this process knows binds its id; one it does not
//! know inserts the part in its own statement (`ON CONFLICT DO SELECT` on
//! `PostgreSQL` 19, a statement before it on 18, [`FindOrStore`]) and
//! learns the id once another transaction's commit made the row. No openEHR
//! spec governs the storage: our own design.

use std::collections::BTreeMap;
use std::sync::Arc;

use arc_swap::ArcSwap;
use sha2::{Digest as _, Sha256};

use crate::db::server_version::FindOrStore;
use crate::storage::sql_text::SqlText;

/// The most shared parts a process keeps ids for; a part past it is inserted
/// by its statement every time, which stays correct.
const KEPT: usize = 4096;

/// A shared part: its members and the SHA-256 of its JSON text, its key. The
/// text is written only for a statement that inserts the part.
#[derive(Debug, Clone)]
pub struct SharedPart<'a> {
    system_id: &'a str,
    committer: Option<String>,
    description: Option<String>,
    digest: [u8; 32],
}

impl<'a> SharedPart<'a> {
    /// The part of `system_id`, with the canonical JSON text of the committer
    /// and of the description when they are shared.
    #[must_use]
    pub fn new(system_id: &'a str, committer: Option<String>, description: Option<String>) -> Self {
        let mut part = Self {
            system_id,
            committer,
            description,
            digest: [0; 32],
        };
        let mut hasher = Sha256::new();
        part.write(|piece| hasher.update(piece));
        part.digest = hasher.finalize().into();
        part
    }

    /// Hands the part's JSON text to `out` piece by piece.
    fn write(&self, mut out: impl FnMut(&str)) {
        out("{\"committer\":");
        out(self.committer.as_deref().unwrap_or("null"));
        out(",\"description\":");
        out(self.description.as_deref().unwrap_or("null"));
        out(",\"system_id\":\"");
        let mut rest = self.system_id;
        while let Some((at, c, escaped)) = rest
            .char_indices()
            .find_map(|(at, c)| escape(c).map(|escaped| (at, c, escaped)))
        {
            let (plain, special) = rest.split_at(at);
            out(plain);
            out(escaped);
            rest = special.split_at(c.len_utf8()).1;
        }
        out(rest);
        out("\"}");
    }

    /// The part's JSON text, which its insert binds.
    #[must_use]
    pub fn content(&self) -> String {
        let mut text = String::new();
        self.write(|piece| text.push_str(piece));
        text
    }

    /// The part's key.
    #[must_use]
    pub fn digest(&self) -> &[u8; 32] {
        &self.digest
    }
}

/// The JSON escape of `c` when it needs one: a quote, a backslash or a
/// control character (RFC 8259 §7).
fn escape(c: char) -> Option<&'static str> {
    const CONTROL: [&str; 32] = [
        "\\u0000", "\\u0001", "\\u0002", "\\u0003", "\\u0004", "\\u0005", "\\u0006", "\\u0007",
        "\\u0008", "\\u0009", "\\u000a", "\\u000b", "\\u000c", "\\u000d", "\\u000e", "\\u000f",
        "\\u0010", "\\u0011", "\\u0012", "\\u0013", "\\u0014", "\\u0015", "\\u0016", "\\u0017",
        "\\u0018", "\\u0019", "\\u001a", "\\u001b", "\\u001c", "\\u001d", "\\u001e", "\\u001f",
    ];
    match c {
        '"' => Some("\\\""),
        '\\' => Some("\\\\"),
        _ => u8::try_from(c)
            .ok()
            .and_then(|byte| CONTROL.get(usize::from(byte)))
            .copied(),
    }
}

/// The ids of the shared parts one domain's table holds that this process
/// has seen committed, read without a lock.
#[derive(Debug, Default)]
pub struct SharedIds {
    ids: ArcSwap<BTreeMap<[u8; 32], i32>>,
}

impl SharedIds {
    /// The id of the part `digest`, when this process has seen it.
    #[must_use]
    pub fn get(&self, digest: &[u8; 32]) -> Option<i32> {
        self.ids.load().get(digest).copied()
    }

    /// Keeps the id of a part another transaction committed.
    pub fn remember(&self, digest: [u8; 32], id: i32) {
        self.ids.rcu(|ids| {
            if ids.len() >= KEPT || ids.contains_key(&digest) {
                return Arc::clone(ids);
            }
            let mut next = BTreeMap::clone(ids);
            next.insert(digest, id);
            Arc::new(next)
        });
    }
}

/// The shared parts of both pseudonymisation domains, each table numbering
/// its own.
#[derive(Debug, Default)]
pub struct AuditShares {
    clinical: SharedIds,
    party: SharedIds,
}

impl AuditShares {
    /// The ids of the party domain's parts when `party`, else the clinical
    /// domain's.
    #[must_use]
    pub fn of(&self, party: bool) -> &SharedIds {
        if party { &self.party } else { &self.clinical }
    }
}

/// How one audit of a statement names its shared part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SharedRef {
    /// The part's id, bound in the audit's first parameter.
    Known(i32),
    /// The part's JSON text, bound in the audit's first parameter, inserted
    /// by the CTE of the given index unless the table holds it.
    New(usize),
}

/// What the text of a statement with one audit depends on of its shared
/// part: known, or new and found or stored by the server's form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SinglePart {
    /// The part's id is bound.
    Known,
    /// The statement finds or stores the part by the form.
    New(FindOrStore),
}

impl SinglePart {
    /// Every kind, in the order a per-kind cache holds them.
    pub(crate) const ALL: [Self; 3] = [
        Self::Known,
        Self::New(FindOrStore::DoSelect),
        Self::New(FindOrStore::InsertThenRead),
    ];

    /// The kind of an audit whose part `shared` names, on a server of `form`.
    pub(crate) fn of(shared: SharedRef, form: FindOrStore) -> Self {
        match shared {
            SharedRef::Known(_) => Self::Known,
            SharedRef::New(_) => Self::New(form),
        }
    }

    /// The entry of `texts`, a per-kind cache in [`SinglePart::ALL`] order,
    /// for this kind.
    pub(crate) fn pick<T>(self, texts: &[T; 3]) -> &T {
        let [known, do_select, insert_then_read] = texts;
        match self {
            Self::Known => known,
            Self::New(FindOrStore::DoSelect) => do_select,
            Self::New(FindOrStore::InsertThenRead) => insert_then_read,
        }
    }
}

/// The shared parts of one statement's audits: how each audit names its
/// part, the parts the statement inserts, once each, and how the server
/// finds or stores them.
#[derive(Debug)]
pub(crate) struct SharedPlan {
    refs: Vec<SharedRef>,
    new: Vec<[u8; 32]>,
    form: FindOrStore,
    contents: Vec<String>,
}

impl SharedPlan {
    /// The plan of `parts`, the statement's audits in order, against the ids
    /// `known` holds, on a server of `form`.
    pub(crate) fn of<'p, 'a: 'p>(
        known: &SharedIds,
        parts: impl Iterator<Item = &'p SharedPart<'a>>,
        form: FindOrStore,
    ) -> Self {
        let mut plan = Self {
            refs: Vec::new(),
            new: Vec::new(),
            form,
            contents: Vec::new(),
        };
        for part in parts {
            let shared = match known.get(&part.digest) {
                Some(id) => SharedRef::Known(id),
                None => SharedRef::New(
                    plan.new
                        .iter()
                        .position(|digest| *digest == part.digest)
                        .unwrap_or_else(|| {
                            plan.new.push(part.digest);
                            if form == FindOrStore::InsertThenRead {
                                plan.contents.push(part.content());
                            }
                            plan.new.len() - 1
                        }),
                ),
            };
            plan.refs.push(shared);
        }
        plan
    }

    /// The plan whose one audit's part is of the kind `part`: what a
    /// statement text cached per kind is built from.
    pub(crate) fn single(part: SinglePart) -> Self {
        match part {
            SinglePart::New(form) => Self {
                refs: vec![SharedRef::New(0)],
                new: vec![[0; 32]],
                form,
                contents: Vec::new(),
            },
            SinglePart::Known => Self {
                refs: vec![SharedRef::Known(0)],
                new: Vec::new(),
                form: FindOrStore::DoSelect,
                contents: Vec::new(),
            },
        }
    }

    /// Stores on `conn` the parts the statement names and the table may not
    /// hold, when the server's form reads them rather than storing them in
    /// the statement ([`FindOrStore::InsertThenRead`]); nothing otherwise.
    ///
    /// # Errors
    /// The driver's error.
    pub(crate) async fn store_new(&self, conn: &mut sqlx::PgConnection) -> Result<(), sqlx::Error> {
        store_parts(conn, &self.contents).await
    }

    /// How the audit at `index` names its part.
    #[expect(
        clippy::indexing_slicing,
        reason = "a plan holds one reference per audit of the statement it was made for"
    )]
    pub(crate) fn audit(&self, index: usize) -> SharedRef {
        self.refs[index]
    }

    /// Whether the statement inserts a part.
    pub(crate) fn inserts(&self) -> bool {
        !self.new.is_empty()
    }

    /// How the server finds or stores the plan's new parts.
    pub(crate) fn form(&self) -> FindOrStore {
        self.form
    }

    /// What of the plan a statement's text depends on: for each audit, the
    /// index of the part it inserts, `None` for a known part.
    pub(crate) fn shape(&self) -> Vec<Option<usize>> {
        self.refs
            .iter()
            .map(|shared| match shared {
                SharedRef::Known(_) => None,
                SharedRef::New(at) => Some(*at),
            })
            .collect()
    }

    /// Writes to `sql` the CTEs inserting the statement's new parts, each
    /// from the first parameter of the first audit naming it, the audits'
    /// first parameters being `firsts`, `lead` before the first and `, `
    /// before each later one; whether it wrote one.
    pub(crate) fn ctes(&self, sql: &mut SqlText, firsts: &[usize], lead: &'static str) -> bool {
        let mut wrote = false;
        for at in 0..self.new.len() {
            let Some(first) = self
                .refs
                .iter()
                .zip(firsts)
                .find(|(shared, _)| **shared == SharedRef::New(at))
                .map(|(_, first)| *first)
            else {
                continue;
            };
            sql.push(if wrote { ", " } else { lead });
            insert_cte(sql, at, first, self.form);
            wrote = true;
        }
        wrote
    }

    /// Writes to `sql` the result column naming, for each new part in
    /// order, its id when another transaction committed it, else NULL;
    /// nothing when every part is known.
    pub(crate) fn learned_column(&self, sql: &mut SqlText) {
        if self.new.is_empty() {
            return;
        }
        sql.push(", ARRAY[");
        for at in 0..self.new.len() {
            if at > 0 {
                sql.push(", ");
            }
            sql.push("(SELECT CASE WHEN ours THEN NULL ELSE id END FROM s")
                .index(at)
                .push(")");
        }
        sql.push("]::int4[] AS shared_learned");
    }

    /// Keeps in `known` each id the statement's result `learned` names.
    pub(crate) fn remember(&self, known: &SharedIds, learned: &[Option<i32>]) {
        for (digest, id) in self.new.iter().zip(learned) {
            if let Some(id) = id {
                known.remember(*digest, *id);
            }
        }
    }
}

/// Writes to `sql` the value an audit's insert stores as its shared part,
/// for an audit whose first parameter is `first`.
pub(crate) fn shared_value(sql: &mut SqlText, shared: SharedRef, first: usize) {
    match shared {
        SharedRef::Known(_) => sql.param(first),
        SharedRef::New(at) => sql.push("(SELECT id FROM s").index(at).push(")"),
    };
}

/// Stores on `conn`, in digest order, each part whose JSON text `contents`
/// holds and the table does not; nothing when `contents` is empty. The insert
/// waits for a concurrent writer of the same part, so a statement after it
/// under `READ COMMITTED` reads the row either way ([`FindOrStore`]).
///
/// # Errors
/// The driver's error.
pub(crate) async fn store_parts(
    conn: &mut sqlx::PgConnection,
    contents: &[String],
) -> Result<(), sqlx::Error> {
    if contents.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO commit_audit_shared (digest, system_id, description, committer) \
         SELECT sha256(convert_to(p.part, 'UTF8')), j->>'system_id', \
         nullif(j->'description', 'null'::jsonb), nullif(j->'committer', 'null'::jsonb) \
         FROM unnest($1::text[]) AS p(part), LATERAL (SELECT p.part::jsonb AS j) q \
         ORDER BY 1 ON CONFLICT (digest) DO NOTHING",
    )
    .bind(contents)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// The CTE `s{at}` that answers the id of the part whose JSON text is
/// `$first` and whether this transaction wrote the row. Under
/// [`FindOrStore::DoSelect`] it stores the part unless the table holds it, and
/// a part a concurrent commit stores first is answered once that commit ends
/// (PostgreSQL 19, `INSERT`, "ON CONFLICT DO SELECT ... allows an atomic
/// INSERT or SELECT outcome"); under [`FindOrStore::InsertThenRead`] it reads
/// the row [`SharedPlan::store_new`] stored.
fn insert_cte(sql: &mut SqlText, at: usize, first: usize, form: FindOrStore) {
    if form == FindOrStore::InsertThenRead {
        sql.push("s")
            .index(at)
            .push(
                " AS ( SELECT id, xmin = pg_current_xact_id()::xid AS ours \
                 FROM commit_audit_shared WHERE digest = sha256(convert_to(",
            )
            .param(first)
            .push(", 'UTF8')) )");
        return;
    }
    sql.push("s")
        .index(at)
        .push(
            " AS ( INSERT INTO commit_audit_shared (digest, system_id, description, committer) \
             SELECT sha256(convert_to(",
        )
        .param(first)
        .push(
            ", 'UTF8')), j->>'system_id', \
             nullif(j->'description', 'null'::jsonb), nullif(j->'committer', 'null'::jsonb) \
             FROM (SELECT ",
        )
        .param(first)
        .push(
            "::jsonb AS j) p \
             ON CONFLICT (digest) DO SELECT \
             RETURNING id, xmin = pg_current_xact_id()::xid AS ours )",
        );
}

#[cfg(test)]
mod tests {
    use super::{SharedIds, SharedPart, SharedPlan, SharedRef};
    use crate::db::server_version::FindOrStore;

    #[test]
    fn a_part_is_keyed_by_its_text() {
        let part = SharedPart::new("sys", Some(r#"{"_type":"PARTY_SELF"}"#.to_owned()), None);
        assert_eq!(
            part.content(),
            r#"{"committer":{"_type":"PARTY_SELF"},"description":null,"system_id":"sys"}"#
        );
        let quoted = SharedPart::new("a\"b\\c\u{1}", None, None);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&quoted.content()).expect("JSON")["system_id"],
            "a\"b\\c\u{1}"
        );
        assert_ne!(
            part.digest(),
            SharedPart::new("sys", None, None).digest(),
            "a different part has a different key"
        );
    }

    #[test]
    fn a_statement_inserts_each_unknown_part_once() {
        let known = SharedIds::default();
        let first = SharedPart::new("a", None, None);
        let second = SharedPart::new("b", None, None);
        known.remember(*second.digest(), 7);
        let plan = SharedPlan::of(
            &known,
            [&first, &second, &first].into_iter(),
            FindOrStore::DoSelect,
        );
        assert!(plan.inserts());
        assert_eq!(plan.audit(0), SharedRef::New(0));
        assert_eq!(plan.audit(1), SharedRef::Known(7));
        assert_eq!(plan.audit(2), SharedRef::New(0));
        let mut ctes = crate::storage::sql_text::SqlText::new();
        assert!(plan.ctes(&mut ctes, &[1, 6, 11], ", "));
        assert_eq!(ctes.finish().matches(" AS (").count(), 1);
        plan.remember(&known, &[Some(9)]);
        assert_eq!(known.get(first.digest()), Some(9));
    }

    #[test]
    fn on_postgresql_18_the_statement_reads_the_parts_a_statement_before_it_stores() {
        let known = SharedIds::default();
        let first = SharedPart::new("a", None, None);
        let second = SharedPart::new("b", None, None);
        let plan = SharedPlan::of(
            &known,
            [&first, &second, &first].into_iter(),
            FindOrStore::InsertThenRead,
        );
        assert_eq!(plan.contents, [first.content(), second.content()]);
        let mut ctes = crate::storage::sql_text::SqlText::new();
        assert!(plan.ctes(&mut ctes, &[1, 6, 11], ", "));
        let text = ctes.finish();
        assert_eq!(text.matches(" AS (").count(), 2);
        assert!(!text.contains("INSERT"), "{text}");
        assert!(!text.contains("DO SELECT"), "{text}");
        let do_select = SharedPlan::of(&known, [&first].into_iter(), FindOrStore::DoSelect);
        assert!(
            do_select.contents.is_empty(),
            "PostgreSQL 19 stores the part in the statement"
        );
    }
}
