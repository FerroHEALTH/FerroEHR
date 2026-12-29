// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The statement one read of the feed runs, and the row it answers.

use serde_json::{Map, Value};
use sqlx::types::Json;

use super::OutboxDomain;

/// The highest pruned `seq` beside the rows after a position, in one
/// snapshot, so no prune comes between the two; the row columns are `NULL`
/// when no row follows. A clinical row says whether its EHR carries a legal
/// mark, and one written again for a single reader (`$3`) is that reader's
/// alone; only the clinical schema has either.
pub(super) const fn feed_sql(domain: OutboxDomain) -> &'static str {
    match domain {
        OutboxDomain::Clinical => {
            "SELECT h.pruned_through, f.seq, f.envelope, f.ehr_id, f.contribution_id, f.marked, \
                 EXISTS (SELECT 1 FROM event_outbox_withheld w WHERE w.reader = $3) AS withheld, \
                 (SELECT rr.policy FROM request_revisions rr) AS policy_revision, \
                 (SELECT rr.definitions FROM request_revisions rr) AS definition_revision \
             FROM event_outbox_horizon h LEFT JOIN LATERAL ( \
                 SELECT o.seq, o.envelope, o.ehr_id, o.contribution_id, \
                     EXISTS (SELECT 1 FROM ehr e WHERE e.id = o.ehr_id \
                         AND (e.restricted_at IS NOT NULL \
                              OR (e.research_objected_at IS NOT NULL \
                                  AND e.research_objection_ground IS NULL))) AS marked \
                 FROM event_outbox o \
                 WHERE o.seq > $1 AND (o.reader IS NULL OR o.reader = $3) \
                 ORDER BY o.seq LIMIT $2) f ON true \
             ORDER BY f.seq"
        }
        OutboxDomain::Party => {
            "SELECT h.pruned_through, f.seq, f.envelope, f.ehr_id, f.contribution_id, \
                 false AS marked, false AS withheld, \
                 NULL::bigint AS policy_revision, NULL::bigint AS definition_revision \
             FROM event_outbox_horizon h LEFT JOIN LATERAL ( \
                 SELECT o.seq, o.envelope, o.ehr_id, o.contribution_id FROM event_outbox o \
                 WHERE o.seq > $1 ORDER BY o.seq LIMIT $2) f ON true \
             ORDER BY f.seq"
        }
    }
}

/// One row of [`feed_sql`]: the highest pruned `seq`, then the stored outbox
/// row and whether its EHR is marked, all `None` when no row follows the
/// position, whether the reader has withheld events, and the policy and
/// definition revisions, which the party schema does not hold.
pub(super) type FeedRow = (
    i64,
    Option<i64>,
    Option<Json<Map<String, Value>>>,
    Option<uuid::Uuid>,
    Option<uuid::Uuid>,
    Option<bool>,
    bool,
    Option<i64>,
    Option<i64>,
);
