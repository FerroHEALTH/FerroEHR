// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The journal of withdrawals: what a restore must not bring back, kept
//! outside the database.
//!
//! An erasure, a restriction, an objection, an opt-out and an ended access go
//! on after a restore (GDPR Art. 5(2), 17, 18 and 21,
//! `docs/law/eu/gdpr/text.html`; Regulation (EU) 2025/327 Art. 8 and 10,
//! `docs/law/eu/ehds/text.html`). Each is noted in its
//! own transaction and taken up in the table `withdrawal` of its store, from which
//! the server copies it to the journal
//! ([`journal`]). A store that stands behind its journal was restored. No
//! openEHR spec governs a restore: our own design (#8361).

pub mod access;
pub mod disk;
pub mod journal;
mod now;
pub mod restore;
pub mod store;
pub mod watched;
