// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Membership.en';

/** The words of a membership in Dutch. */
export const membership: typeof en.membership = {
    title: 'Lidmaatschap',
    heading: '{member} in {team}',
    unnamed: 'Geen naam',
    member: 'Lid',
    team: 'Team of afdeling',
    role: 'Rol in het team',
    noRole: 'Geen rol',
    period: 'Periode',
    span: '{from} tot en met {until}',
    spanTo: 'tot en met {until}',
    spanless: 'Geen eerste of laatste dag',
    open: 'open',
    owner: 'Beheerd door',
    ownerCdr: 'Het CDR',
    ownerProvider: 'De identiteitsprovider',
    owned: 'De identiteitsprovider beheert dit lidmaatschap. Wijzig het daar: een wijziging hier zou niet blijven staan.',
    states: {
        live: 'Van kracht',
        planned: 'Nog niet begonnen',
        ended: 'Beëindigd',
        unreadable: 'Geeft geen toegang',
    } as Record<string, string>,
    created: 'Toegevoegd',
    logged: 'Dat u dit lidmaatschap bekijkt, wordt gelogd.',
    add: 'Lidmaatschap toevoegen',
    addToPerson: 'Maakt {party} lid van een zorgteam of afdeling.',
    addToTeam: 'Maakt een persoon lid van {party}.',
    addConfirm: 'Toevoegen',
    search: 'Naam of identificatie',
    from: 'Van',
    until: 'Tot en met',
    untilLine: 'De laatste dag. Laat leeg zolang het lidmaatschap open is.',
    effect: 'Wat dit doet',
    effectAlways:
        '{member} mag de dossiers openen van de patiënten die onder de zorg van {team} vallen, zonder eerste of laatste dag.',
    effectFrom: 'Vanaf {from} mag {member} de dossiers openen van de patiënten die onder de zorg van {team} vallen.',
    effectTo:
        '{member} mag de dossiers openen van de patiënten die onder de zorg van {team} vallen, tot en met {until}.',
    effectSpan:
        'Van {from} tot en met {until} mag {member} de dossiers openen van de patiënten die onder de zorg van {team} vallen.',
    effectPolicy:
        'Het toegangsbeleid beslist nog steeds over elke toegang, zoals wat een rol mag zien. Een lidmaatschap dat u voor uzelf schrijft, opent niets.',
    audited: 'Het CDR bewaart dit als een versie met uw naam.',
    cancel: 'Annuleren',
    change: 'Wijzigen…',
    changeTitle: 'Het lidmaatschap wijzigen',
    changeLine: 'Bewaart een nieuwe versie. Wat u laat staan, blijft zoals het is.',
    save: 'Bewaren',
    kept: 'Bewaard als {value}. Dat blijft zo, tenzij u iets anders kiest.',
    end: 'Beëindigen…',
    endTitle: 'Dit lidmaatschap beëindigen?',
    endLine:
        'Vanaf vandaag kan {member} via dit lidmaatschap de dossiers van de patiënten onder de zorg van {team} niet meer openen. Het CDR bewaart de geschiedenis.',
    endConfirm: 'Lidmaatschap beëindigen',
    stale: 'Iemand heeft een nieuwere versie bewaard sinds deze pagina openging. Open het lidmaatschap opnieuw.',
    notBegun: 'Dit lidmaatschap is nog niet begonnen en kan dus niet worden beëindigd. Wijzig de periode.',
    outOfUse: 'Dit lidmaatschap is opgeslagen als inactief of afgebroken en wordt daarom hier niet gewijzigd.',
    errors: {
        other: 'Kies een persoon en een zorgteam of afdeling.',
        from: 'Geef de eerste dag.',
        until: 'De laatste dag ligt voor de eerste.',
    } as Record<string, string>,
    refusals: {
        '403': 'U mag geen lidmaatschappen schrijven. Een beheerder of het roostersysteem doet dat.',
        '422': 'Het CDR accepteert dit lid, dit team of deze periode niet.',
    } as Record<string, string>,
};

/** The page's name in the breadcrumbs. */
export const nav: typeof en.nav = {
    membership: 'Lidmaatschap',
};

/** What the shell says once after a write of this page. */
export const notices: typeof en.notices = {
    membershipAdded: 'Het CDR heeft het lidmaatschap bewaard.',
    membershipChanged: 'Het CDR heeft het gewijzigde lidmaatschap bewaard.',
    membershipEnded: 'Het lidmaatschap is beëindigd.',
};
