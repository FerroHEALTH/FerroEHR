// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The epoch the writers learn the ids of search tokens under, in the audit
//! store's two intake statements.
//!
//! A writer remembers the ids the store gave its search tokens and names them
//! in later statements. Retention moves `audit.audit_search_token_epoch` when
//! it deletes a token. A restored store can hold the same count beside other
//! ids (#8571), so the epoch also covers what a restore changes: the start of
//! the database server, which every restore of its files needs, and the file
//! of the token table, which a restore from a dump makes anew, in another
//! database too. No specification governs it: our own design.

/// The epoch as a `bigint`: a hash of the count retention moves, the start of
/// the database server and the file of the token table.
///
/// The statement reads it once its shared hold on the tokens is granted. It
/// reads no table.
macro_rules! token_epoch {
    () => {
        "pg_catalog.hashtextextended( \
         pg_catalog.pg_relation_filepath('audit.audit_search_token'::regclass) || ' ' \
         || extract(epoch FROM pg_catalog.pg_postmaster_start_time())::text, \
         coalesce(pg_catalog.pg_sequence_last_value( \
         'audit.audit_search_token_epoch'::regclass), 0))"
    };
}

pub(crate) use token_epoch;
