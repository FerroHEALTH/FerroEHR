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
    noRelationships: 'Deze partij neemt aan geen relatie deel die u mag lezen.',
    noMoreRelationships: 'Geen relaties meer.',
    // De soorten relatie die de toegangsterminologie noemt.
    relationshipCodes: {
        acts_for: 'Handelt voor',
        member_of: 'Lid van',
        related_to: 'Verwant aan',
        represents: 'Vertegenwoordigt',
        under_care_of: 'Onder zorg van',
    } as Record<string, string>,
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
    care: 'Zorg',
    careCaption: 'De zorgrelaties die deze partij bereiken',
    careOfTeam: 'Patiënten voor wie deze partij vandaag zorgt. De leden hebben deze zorgrelaties.',
    careOfCarer: 'Patiënten voor wie deze partij vandaag zorgt, zelf of als lid van een team.',
    careLogged: 'Uw inzage van deze lijst wordt gelogd voor elke patiënt erop.',
    patient: 'Patiënt',
    careRole: 'Zorgrol',
    since: 'Sinds',
    members: 'Leden',
    memberCount: { one: '{count} lid', other: '{count} leden' },
    heldBy: 'Via',
    heldDirectly: 'Deze partij zelf',
    noCare: 'Geen zorgrelatie die u mag lezen bereikt deze partij vandaag.',
    noMoreCare: 'Geen zorgrelaties meer.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    party: 'Partij',
};
