// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The viewer's middleware: the CSP with a nonce, `no-store` on every
//! response, the shared Inertia props and the live-session gate.

pub mod content_security_policy;
pub mod handle_inertia_requests;
pub mod privacy_headers;
pub mod readable_record;
pub mod signed_in;
pub mod viewer_page;
