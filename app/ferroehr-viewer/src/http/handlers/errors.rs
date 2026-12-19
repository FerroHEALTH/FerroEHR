// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The fallback: every path no route names answers the not-found page.

/// Any path no route names.
///
/// # Errors
/// Always the `404` that renders the `Error` page.
pub async fn not_found() -> laravel::Result<()> {
    laravel::abort!(404)
}
