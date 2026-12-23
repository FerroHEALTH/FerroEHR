// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { useLocale } from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';
import { magnitudeWriter } from '@/lib/magnitude';
import type { ReadingWords, UnitSymbols } from '@/lib/rm';

/** How the page reads a composition's values: its units by `symbols`, its words and numbers in its language. */
export function useReadingWords(symbols: UnitSymbols): ReadingWords {
    const words = useViewerMessages().values;
    const magnitude = magnitudeWriter(useLocale());
    return { symbols, words, by: { magnitude, yes: words.yes, no: words.no } };
}
