// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { useLocale } from '@ferrohealth/ui';
import { usePage } from '@inertiajs/react';
import { useMemo } from 'react';

import { useViewerMessages } from '@/lang';
import { recordedWriter, type WriteRecorded } from '@/lib/recorded';

/**
 * The writers of a record's dates and times in the page's language, time zone and date format. A time
 * the CDR states itself is `useFormat()`'s; `lib/recorded.ts` has the rule.
 */
export function useRecorded(): WriteRecorded {
    const locale = useLocale();
    const { preferences, site } = usePage().props;
    const words = useViewerMessages().recordedTime;
    const timeZone = preferences.timeZone ?? site.time_zone;
    return useMemo(
        () => recordedWriter(locale, timeZone, preferences.dateFormat, words),
        [locale, timeZone, preferences.dateFormat, words],
    );
}
