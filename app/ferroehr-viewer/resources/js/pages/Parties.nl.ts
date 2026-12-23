// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Parties.en';

/** The words of `pages/Parties.tsx` in Dutch. */
export const parties: typeof en.parties = {
    title: 'Partijen',
    newParty: 'Nieuwe partij',
    line: 'De demografische partijen in het CDR: personen, organisaties, groepen, rollen en agenten. Elke inzage wordt gelogd.',
    search: 'Zoek op naam of identificatie',
    caption: 'De partijen van het CDR, nieuwste eerst',
    party: 'Partij',
    kind: 'Soort',
    identifier: 'Identificatie',
    roles: 'Rollen',
    relationships: 'Relaties',
    clearFilter: 'Filter wissen',
    kinds: {
        PERSON: 'Persoon',
        ORGANISATION: 'Organisatie',
        GROUP: 'Groep',
        AGENT: 'Agent',
        ROLE: 'Rol',
    } as Record<string, string>,
    open: 'Partij openen',
    unnamed: 'Geen naam',
    identifierLabel: 'de identificatie van {name}',
    revealRefused: 'Het CDR gaf de identificatie niet vrij.',
    rolesFailed: 'Het CDR noemde de rollen niet ({status}).',
    relationshipsFailed: 'Het CDR heeft de relaties niet geteld ({status}).',
    relationshipsLine: 'Zorgrelaties tellen niet mee; de pagina van een partij toont ze.',
    none: 'Het CDR bevat nog geen partij.',
    noMatch: 'Geen partij past bij deze zoekopdracht.',
    count: { one: '{count} partij', other: '{count} partijen' },
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    parties: 'Partijen',
};
