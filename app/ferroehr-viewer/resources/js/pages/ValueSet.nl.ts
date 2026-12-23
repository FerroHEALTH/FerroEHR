// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './ValueSet.en';

/** The words of `pages/ValueSet.tsx` in Dutch. */
export const valueSet: typeof en.valueSet = {
    version: 'versie {version}',
    count: { one: '{count} code', other: '{count} codes' },
    copyUrl: 'URL kopiëren',
    copyId: 'Id kopiëren',
    codes: 'Codes',
    code: 'Code',
    display: 'Weergave',
    noDisplay: 'Geen weergavetekst',
    none: 'Deze waardenlijst bevat geen codes.',
    validate: 'Een code controleren',
    system: 'Codestelsel',
    check: 'Controleren',
    held: 'In deze waardenlijst',
    notHeld: 'Niet in deze waardenlijst',
};

export const nav: typeof en.nav = {
    terminology: 'Terminologie',
    valueSets: 'Waardenlijsten',
};
