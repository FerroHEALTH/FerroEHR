// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The refusals several operations of the Admin group declare word for word,
//! each as a response map an operation's `responses(...)` names.

/// No valid principal, on an operation ITS-REST defines.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 401,
    description = "Unauthenticated (auth enabled, no valid principal). Our own \
                   authorization design — the released operation carries \
                   `security: []` and declares no such branch (see the module \
                   docs)."
)]
pub(super) struct ReleasedRouteUnauthenticated;

/// A caller outside the Admin class.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 403,
    description = "Authenticated but not in the Admin class. Our own \
                   authorization design."
)]
pub(super) struct NotAdmin;

/// No valid principal, on a route of our own.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 401,
    description = "Unauthenticated (auth enabled, no valid principal). Our own \
                   authorization design."
)]
pub(super) struct Unauthenticated;

/// A route of our own while the admin API is off.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 405,
    description = "The admin API is disabled on this server \
                   (`AppConfig::api.admin`, default false). This route has no \
                   released file, so its ground is the cross-cutting overview \
                   rule — \"If a method is recognized but not allowed for the \
                   target resource, the response SHOULD be `405 Method Not \
                   Allowed` status code\" (`Requests_and_responses.md` §\"HTTP \
                   Methods\") — not the bulk-delete NOTE, which governs only \
                   that one operation.",
    headers(
        ("Allow" = String,
         description = "EMPTY — mandatory on every `405` (RFC 9110 §15.5.6) and \
                        emitted here explicitly because the status comes from a \
                        matched handler; the empty field value is RFC 9110 \
                        §10.2.1's own case for a resource \"temporarily disabled \
                        by configuration\".")
    )
)]
pub(super) struct ExtensionRouteDisabled;
