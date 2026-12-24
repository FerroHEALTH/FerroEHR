// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { useLocale } from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';
import { durationWriter } from '@/lib/duration';
import { magnitudeWriter } from '@/lib/magnitude';
import type { ReadingWords, UnitSymbols } from '@/lib/rm';
import { useRecorded } from '@/lib/use-recorded';

/** How the page reads a composition's values: its units by `symbols`, its words and numbers in its language. */
export function useReadingWords(symbols: UnitSymbols): ReadingWords {
    const words = useViewerMessages().values;
    const locale = useLocale();
    const { written, full, clock } = useRecorded();
    const by = { magnitude: magnitudeWriter(locale), yes: words.yes, no: words.no, date: full, time: clock };
    return { symbols, words, by, when: written, lasts: durationWriter(locale) };
}
