// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Terminology.en';

/** The words of `pages/Terminology.tsx` in Dutch. */
export const lookUp: typeof en.lookUp = {
    title: 'Terminologie',
    line: 'Zoek een code op in de terminologieserver waartegen het CDR gecodeerde tekst valideert.',
    unserved: {
        '404': 'Het CDR kent dit codesysteem niet, of de terminologie-uitbreiding staat uit (api.terminology).',
    },
    term: 'Code of tekst',
    look: 'Opzoeken',
    matches: 'Gevonden',
    count: { one: '{count} concept', other: '{count} concepten' },
    code: 'Code',
    text: 'Voorkeursterm',
    status: 'Status',
    active: 'Actief',
    inactive: 'Inactief',
    none: 'Geen concept gevonden.',
    open: 'Concept openen',
    hierarchy: 'Hiërarchie',
    copy: 'Code kopiëren',
    noText: 'Geen term',
    parents: 'Bovenliggend',
    children: 'Onderliggend',
    language: 'Naam ({language})',
    name: 'Andere naam',
};

export const nav: typeof en.nav = {
    lookUp: 'Opzoeken',
};
