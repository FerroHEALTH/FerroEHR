// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './TerminologyHierarchy.en';

/** The words of `pages/TerminologyHierarchy.tsx` in Dutch. */
export const hierarchy: typeof en.hierarchy = {
    title: 'Hiërarchie',
    line: 'Loop langs wat boven en onder een code staat, en toets of de ene code onder de andere valt.',
    code: 'Code',
    open: 'Openen',
    around: 'Rond {code}',
    noText: 'Geen term',
    noParents: 'Er staat niets boven dit concept.',
    noChildren: 'Er staat niets onder dit concept.',
    more: { one: 'Nog {count} onderliggend concept', other: 'Nog {count} onderliggende concepten' },
    test: 'Subsumptie toetsen',
    codeA: 'Code A',
    codeB: 'Code B',
    run: 'Toetsen',
    relations: {
        same: 'A en B zijn dezelfde code.',
        below: 'A valt onder B. Een AQL MATCHES op de uitbreiding van B (TERMINOLOGY) vindt dossiers met code A; een op B alleen niet.',
        above: 'B valt onder A. Een AQL MATCHES op de uitbreiding van A (TERMINOLOGY) vindt dossiers met code B; een op A alleen niet.',
        neither: 'Geen van beide codes valt onder de andere.',
    } as Record<string, string>,
};

export const nav: typeof en.nav = {
    hierarchy: 'Hiërarchie',
};
