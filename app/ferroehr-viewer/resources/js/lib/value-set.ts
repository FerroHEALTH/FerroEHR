// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The address of the page of the value set `id`; `terminology` travels in its query. */
export function valueSetHref(id: string): string {
    return `/terminology/value-sets/${encodeURIComponent(id)}`;
}
