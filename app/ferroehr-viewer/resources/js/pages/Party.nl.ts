// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Party.en';

/** The words of `pages/Party.tsx` in Dutch. */
export const party: typeof en.party = {
    title: 'Partij',
    edit: 'Bewerken',
    views: 'Weergaven van deze partij',
    unnamed: 'Geen naam',
    versionLine: 'versie {version}',
    identifierLabel: 'de identificatie van {name}',
    revealRefused: 'Het CDR gaf de identificatie niet vrij.',
    relationships: 'Relaties',
    relationshipsCount: '{count}, waarvan {live} lopend',
    noRelationships: 'Deze partij neemt aan geen relatie deel.',
    otherParty: 'Andere partij',
    relationship: 'Relatie',
    direction: 'Richting',
    period: 'Periode',
    periodRange: '{from} tot {to}',
    outgoing: 'Uitgaand',
    incoming: 'Inkomend',
    open: 'open',
    unknown: 'onbekend',
    details: 'Gegevens',
    noDetails: 'Deze partij bevat geen gegevens.',
    languages: 'Talen',
    identifiers: 'Identificaties',
    noIdentifiers: 'Deze partij bevat geen identificatie.',
    type: 'Soort',
    id: 'Id',
    issuer: 'Uitgever',
    versions: 'Versies',
    version: 'Versie',
    saved: 'Opgeslagen',
    by: 'Door',
    versionsNote: 'Partijen hebben versies zoals composities; een oudere versie blijft leesbaar.',
    logged: 'Uw inzage van deze partij wordt gelogd.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    party: 'Partij',
};
