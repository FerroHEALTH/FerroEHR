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
    archive: 'Archiveren…',
    restore: 'Terughalen uit archief…',
    archiveTitle: 'Deze partij archiveren?',
    archiveLine:
        'Het CDR verplaatst de partij naar zijn archiefopslag. De eigen pagina gaat nog open, maar de partij verdwijnt uit elke lijst en zoekopdracht. Een patiënt van wie de persoon gearchiveerd is, is niet meer te vinden op naam of geboortedatum.',
    archiveConfirm: 'Partij archiveren',
    restoreTitle: 'Deze partij terughalen?',
    restoreLine: 'Het CDR haalt de partij terug uit zijn archiefopslag, zodat query’s haar weer vinden.',
    restoreConfirm: 'Partij terughalen',
    adminRole: 'Vraagt de admin-API van het CDR en de rol ADMIN.',
    rekey: 'Koppelsleutel wijzigen…',
    rekeyTitle: 'De koppelsleutel wijzigen?',
    rekeyLine:
        'De koppelsleutel verbindt een login met deze persoon. Na de wijziging is een login met de nieuwe sleutel deze persoon, en een login met de oude niet meer.',
    rekeyConfirm: 'Sleutel wijzigen',
    rekeyIssuer: 'Uitgever',
    rekeyIssuerLine: 'De identiteitsprovider, zoals de configuratie van het CDR hem noemt.',
    rekeyIssuerError: 'Noem de uitgever.',
    rekeyKey: 'Id bij de uitgever',
    rekeyKeyLine:
        'Het id dat de uitgever deze persoon geeft. Controleer het: wie ermee inlogt, geldt als deze persoon.',
    rekeyKeyError: 'Geef het id.',
    rekeyRefusals: {
        '403': 'Je hebt de rol ADMIN nodig, en je kunt niet je eigen login koppelen.',
        '404': 'Het CDR heeft deze persoon niet.',
        '405': 'De admin-API van dit CDR staat uit.',
        '409': 'Deze persoon heeft geen sleutel van die uitgever, of de nieuwe sleutel is van iemand anders.',
        '422': 'Het CDR neemt deze uitgever of dit id niet aan.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    party: 'Partij',
};
