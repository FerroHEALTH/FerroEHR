// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { useFormat, useLocale } from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';
import { durationWriter } from '@/lib/duration';
import { magnitudeWriter } from '@/lib/magnitude';
import type { ReadingWords, UnitSymbols } from '@/lib/rm';

/** How the page reads a composition's values: its units by `symbols`, its words and numbers in its language. */
export function useReadingWords(symbols: UnitSymbols): ReadingWords {
    const words = useViewerMessages().values;
    const locale = useLocale();
    const { moment } = useFormat();
    const by = { magnitude: magnitudeWriter(locale), yes: words.yes, no: words.no };
    return { symbols, words, by, when: moment, lasts: durationWriter(locale) };
}
