// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './ValueSets.en';

/** The words of `pages/ValueSets.tsx` in Dutch. */
export const valueSetList: typeof en.valueSetList = {
    title: 'Waardenlijsten',
    line: 'De waardenlijsten van de terminologieserver, en die van de openEHR-terminologie zelf.',
    unserved: {
        '404': 'De terminologie-uitbreiding van het CDR staat uit. De beheerder zet haar aan met api.terminology.',
    },
    from: 'Van',
    server: 'Terminologieserver',
    openehr: 'openEHR-terminologie',
    filter: 'Titel begint met',
    search: 'Zoeken',
    caption: 'De waardenlijsten, elk met haar versie en het aantal codes',
    set: 'Waardenlijst',
    version: 'Versie',
    codes: 'Codes',
    unknown: 'onbekend',
    none: 'Geen waardenlijst gevonden.',
    count: { one: '{count} waardenlijst', other: '{count} waardenlijsten' },
    first: 'Eerste pagina',
    next: 'Volgende pagina',
};
