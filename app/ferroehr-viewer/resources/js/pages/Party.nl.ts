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
    add: {
        title: 'Een relatie toevoegen',
        line: 'Relaties verbinden {party} met een andere partij, bijvoorbeeld de organisatie waar het deel van is.',
        other: 'Andere partij',
        otherParty: 'de andere partij',
        search: 'Zoek partijen op naam of identificatie',
        relationship: 'Relatie',
        relationshipPlaceholder: 'Part of, Employed by, Consults',
        relationshipLine: 'Een eigen naam. Hij geeft niemand toegang tot een dossier.',
        direction: 'Richting',
        outgoing: 'Uitgaand: van {party} naar {other}',
        incoming: 'Inkomend: van {other} naar {party}',
        from: 'Van',
        to: 'Tot en met',
        toLine: 'Laat leeg zolang de relatie loopt.',
        confirm: 'Relatie toevoegen',
        cancel: 'Annuleren',
        refusals: {
            '404': 'Het CDR bevat een van de twee partijen niet meer.',
            '412': 'Iemand heeft intussen een nieuwere versie van de partij opgeslagen. Voeg de relatie opnieuw toe.',
            '422': 'Het CDR weigerde de relatie zoals die hier staat.',
        } as Record<string, string>,
        errors: {
            other: 'Kies een partij uit de zoekresultaten.',
            name: 'Geef de relatie een naam.',
            nameLength: 'De naam van een relatie heeft hoogstens 200 tekens.',
            membership:
                'Een lidmaatschap bepaalt wie dossiers mag openen en wordt daarom niet hier toegevoegd. Gebruik Lidmaatschap toevoegen.',
            direction: 'Kies een richting.',
            lifecycle:
                'De partij waar de relatie begint is inactief of afgebroken. Geef die partij eerst een andere status met Bewerken op de eigen pagina.',
            period: 'De laatste dag kan niet voor de eerste liggen.',
        } as Record<string, string>,
    },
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
    byCommand:
        'Wie het CDR beheert, archiveert en verwijdert een partij, zet die terug en wijzigt een koppelsleutel, met',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    party: 'Partij',
};

export const notices: typeof en.notices = {
    relationshipAdded: 'Het CDR heeft de relatie opgeslagen.',
};
