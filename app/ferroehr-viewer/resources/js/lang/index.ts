// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { useLocale } from '@ferrohealth/ui';

import { en, type Messages } from './en';
import { nl } from './nl';

const catalogs: Record<string, Messages> = { en, nl };

/** The languages the viewer has every word of, each named in itself. */
export const languages = [
    { code: 'en', name: 'English' },
    { code: 'nl', name: 'Nederlands' },
] as const;

/** The viewer's own words in the page's language, the primary subtag of its BCP 47 tag. */
export function useViewerMessages(): Messages {
    return catalogs[useLocale().split('-')[0] ?? 'en'] ?? en;
}

/** A page of the sidebar, by the key of its name in `nav`. */
export type NavKey = keyof Messages['nav'];
