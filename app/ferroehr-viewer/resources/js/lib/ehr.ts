// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { toast } from '@ferrohealth/ui';

/** The address of a record's page `view` (the summary when absent); the path holds the EHR id alone. */
export function recordHref(ehrId: string, view?: string): string {
    return view ? `/patients/${ehrId}/${view}` : `/patients/${ehrId}`;
}

/** Puts `ehrId` on the clipboard and says so with `copied`. */
export function copyEhrId(ehrId: string, copied: string): void {
    void navigator.clipboard.writeText(ehrId).then(() => toast(copied));
}

/** The address of the version `uid` of a composition of the record `ehrId`. */
export function compositionHref(ehrId: string, uid: string): string {
    return `${recordHref(ehrId, 'compositions')}/${encodeURIComponent(uid).replaceAll('%3A', ':')}`;
}
