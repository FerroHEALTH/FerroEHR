// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The two doors between the clinical and party domains (#6320).
//!
//! Where the two domains share a database, a statement of one confirms the
//! copies its decision rests on by reading the other's revisions: a clinical
//! statement the party store's through `party_door.party_revisions(held)`, a party
//! statement the policy and definition revisions from the view
//! `clinical_door.policy_revisions` (#8562). A party commit raises the access
//! fences of the parties it changed through `clinical_door.raise_fences`
//! (#6851). Each door is a schema the other domain's roles may enter, so the
//! boot gate holds it to its functions, each running as its owner with a
//! fixed `search_path`, and its views, each reading with its owner's rights,
//! and nothing else. No openEHR spec governs database
//! roles: our own design.

use sqlx::PgPool;

use super::DbError;
use super::acquire::acquire;
use super::domain::Domain;

/// The schema the party set creates beside its own: the one function the
/// clinical roles may run (`party/0009`).
pub(super) const PARTY_DOOR: &str = "party_door";

/// The schema the clinical set creates beside its own: the two functions the
/// party roles may run (`clinical/0009`, `clinical/0011`) and the one view they
/// may read (`clinical/0036`).
pub(super) const CLINICAL_DOOR: &str = "clinical_door";

/// The first object of the door schema `$1` that is not one of its functions
/// `$2`, each named with its argument types as `name(types)`, running as its
/// owner with a fixed `search_path`, nor one of its views `$3`, each named with
/// its columns as `name(column type, ...)`, reading with its owner's rights,
/// and what is wrong with it.
const BREACH_SQL: &str = "SELECT object, problem FROM (
         SELECT $1 || '.' || c.relname AS object,
                CASE
                    WHEN c.relkind <> 'v' OR c.relname || '(' || (
                        SELECT COALESCE(string_agg(a.attname || ' ' || format_type(a.atttypid, a.atttypmod),
                                                   ', ' ORDER BY a.attnum), '')
                        FROM pg_attribute a WHERE a.attrelid = c.oid AND a.attnum > 0
                    ) || ')' <> ALL ($3)
                        THEN 'is a relation'
                    WHEN EXISTS (
                        SELECT FROM pg_options_to_table(c.reloptions) o
                        WHERE o.option_name = 'security_invoker' AND o.option_value::boolean
                    ) THEN 'does not read as its owner'
                END AS problem
         FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
         WHERE n.nspname = $1
         UNION ALL
         SELECT $1 || '.' || p.proname || '(' || pg_get_function_identity_arguments(p.oid) || ')',
                CASE
                    WHEN p.proname || '(' || oidvectortypes(p.proargtypes) || ')' <> ALL ($2)
                        THEN 'is not the door''s function'
                    WHEN NOT p.prosecdef THEN 'does not run as its owner'
                    WHEN NOT EXISTS (
                        SELECT FROM unnest(p.proconfig) AS c(setting)
                        WHERE c.setting LIKE 'search_path=%'
                    ) THEN 'runs on the caller''s search_path'
                END
         FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace
         WHERE n.nspname = $1
         UNION ALL
         SELECT $1 || '.' || t.typname, 'is a type'
         FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace
         LEFT JOIN pg_type e ON e.oid = t.typelem
         WHERE n.nspname = $1 AND t.typrelid = 0 AND COALESCE(e.typrelid, 0) = 0
     ) breaches
     WHERE problem IS NOT NULL
     ORDER BY object
     LIMIT 1";

/// The functions `$2`, each `name(types)`, and the views `$3`, each
/// `name(column type, ...)`, of the door schema `$1` that the database lacks,
/// comma-separated; `NULL` when it has them all.
const MISSING_SQL: &str = "SELECT string_agg($1 || '.' || lacking.name, ', ' ORDER BY lacking.name)
     FROM (
         SELECT wanted.name FROM unnest($2::text[]) AS wanted (name)
         WHERE NOT EXISTS (
             SELECT FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace
             WHERE n.nspname = $1
               AND p.proname || '(' || oidvectortypes(p.proargtypes) || ')' = wanted.name
         )
         UNION ALL
         SELECT split_part(wanted.name, '(', 1) FROM unnest($3::text[]) AS wanted (name)
         WHERE NOT EXISTS (
             SELECT FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
             WHERE n.nspname = $1 AND c.relname = split_part(wanted.name, '(', 1)
         )
     ) lacking";

/// The functions of `party_door`.
const PARTY_FUNCTIONS: &[&str] = &["party_revisions(pg_snapshot)"];

/// The functions of `clinical_door`.
const CLINICAL_FUNCTIONS: &[&str] = &[
    "policy_revisions()",
    "raise_fences(bytea[], bigint[], xid8[], bigint, bigint)",
];

/// The views of `clinical_door`; `party_door` has none.
const CLINICAL_VIEWS: &[&str] = &["policy_revisions(policy bigint, definitions bigint)"];

/// The exceptions to the grant sweep: the schema `party_door`, which the
/// clinical roles may enter, holds exactly the function
/// `party_revisions(pg_snapshot)`, and the schema `clinical_door`, which the
/// party roles may enter, exactly `policy_revisions()` and
/// `raise_fences(bytea[], bigint[], xid8[], bigint, bigint)`, each running as its owner with a fixed
/// `search_path`, and the view `policy_revisions` of two counters, read with
/// its owner's rights, and nothing else. The door of a set in `resident`, the
/// domains this database holds, has to be there: a restored dump can leave its
/// schema out while the bookkeeping counts its migrations as applied (#8366).
///
/// # Errors
/// [`DbError::PartyDoorBreached`] or [`DbError::ClinicalDoorBreached`] naming
/// the object, [`DbError::DoorMissing`] naming what is absent, or
/// [`DbError::Sqlx`] when a catalog read fails.
pub(super) async fn verify_doors(pool: &PgPool, resident: &[Domain]) -> Result<(), DbError> {
    if let Some((object, problem)) = breach(pool, PARTY_DOOR, PARTY_FUNCTIONS, &[]).await? {
        return Err(DbError::PartyDoorBreached { object, problem });
    }
    if let Some((object, problem)) =
        breach(pool, CLINICAL_DOOR, CLINICAL_FUNCTIONS, CLINICAL_VIEWS).await?
    {
        return Err(DbError::ClinicalDoorBreached { object, problem });
    }
    for domain in resident {
        let (schema, functions, views): (_, _, &[&str]) = match domain {
            Domain::Clinical => (CLINICAL_DOOR, CLINICAL_FUNCTIONS, CLINICAL_VIEWS),
            Domain::Party => (PARTY_DOOR, PARTY_FUNCTIONS, &[]),
            Domain::Audit => continue,
        };
        let missing: Option<String> = sqlx::query_scalar(MISSING_SQL)
            .bind(schema)
            .bind(functions)
            .bind(views)
            .fetch_one(&mut *acquire(pool).await?)
            .await?;
        if let Some(missing) = missing {
            return Err(DbError::DoorMissing { schema, missing });
        }
    }
    Ok(())
}

/// The first object of the door `schema` that is not one of its `functions`,
/// each `name(types)`, or `views`, each `name(column type, ...)`, and what is
/// wrong with it.
async fn breach(
    pool: &PgPool,
    schema: &str,
    functions: &[&str],
    views: &[&str],
) -> Result<Option<(String, &'static str)>, DbError> {
    let breach: Option<(String, String)> = sqlx::query_as(BREACH_SQL)
        .bind(schema)
        .bind(functions)
        .bind(views)
        .fetch_optional(&mut *acquire(pool).await?)
        .await?;
    Ok(breach.map(|(object, problem)| {
        let problem = match problem.as_str() {
            "is a relation" => "is a relation",
            "is a type" => "is a type",
            "does not read as its owner" => "does not read as its owner",
            "does not run as its owner" => "does not run as its owner",
            "runs on the caller's search_path" => "runs on the caller's search_path",
            _ => "is not the door's function",
        };
        (object, problem)
    }))
}
