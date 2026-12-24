// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** A date-time to the minute or finer, with its offset. */
const MOMENT = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(?::\d{2}(?:\.\d+)?)?(?:Z|[+-]\d{2}:\d{2})$/;

/**
 * Whether `text` names one moment the browser reads. BASE's `Iso8601_date_time` also has partial
 * values, a compact form and a decimal comma, which are shown as they are stored.
 */
export function isMoment(text: string): boolean {
    return MOMENT.test(text) && Number.isFinite(Date.parse(text));
}
