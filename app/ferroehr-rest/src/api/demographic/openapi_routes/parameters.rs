// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The descriptions of the parameters several demographic operations take.

/// Describes `Accept` where the answer is a party.
pub(super) const PARTY_ACCEPT: &str = "\
    The canonical response format, `application/json` (default) or \
    `application/xml` (ITS-REST \
    `specifications/parameters/header/Accept_LOCATABLE.yaml`). A \
    Simplified-only `Accept` is `406` (see that response).";

/// Describes `Accept` where the answer is an `ITEM_TAG` list.
pub(super) const TAG_LIST_ACCEPT: &str = "\
    The canonical response format (ITS-REST \
    `specifications/parameters/header/Accept_canonical.yaml`, enum \
    `application/json` | `application/xml`). An ITEM_TAG list is served as \
    `application/json` only — the canonical XML ITS defines no ITEM_TAG type, \
    so the enum's `application/xml` member is stalled shape on this operation \
    and asking for it is `406`.";

/// Describes the `versioned_object_uid` of a `VERSIONED_PARTY`.
pub(super) const VERSIONED_PARTY_UID: &str = "\
    The released parameter, verbatim: \"VERSIONED_PARTY identifier taken from \
    VERSIONED_PARTY.uid.value.\" (ITS-REST \
    `specifications/parameters/path/versioned_object_uid_PARTY.yaml`, `format: \
    uuid`).";

/// Describes `Accept` where the answer is a version of a party.
pub(super) const PARTY_VERSION_ACCEPT: &str = "\
    The canonical response format (ITS-REST \
    `specifications/parameters/header/Accept_canonical.yaml`). This build \
    serves the VERSION as `application/json` or `application/xml`; any other \
    `Accept` is `406`.";
