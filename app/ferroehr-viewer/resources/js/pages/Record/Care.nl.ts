// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Care.en';

/** The words of `pages/Record/Care.tsx` in Dutch. */
export const care: typeof en.care = {
    tab: 'Zorg',
    title: 'Zorg',
    line: 'Het CDR bepaalt welke relaties u mag lezen.',
    caption: 'De zorgrelaties van dit dossier',
    ended: 'Ook beëindigde',
    liveOn: 'Geldig op',
    carer: 'Zorgverlener',
    role: 'Zorgrol',
    period: 'Periode',
    path: 'Weg',
    state: 'Stand',
    span: '{from} tot {until}',
    open: 'open',
    paths: { direct: 'Direct', team: 'Via het team' } as Record<string, string>,
    states: {
        live: 'Geldig',
        planned: 'Nog niet geldig',
        ended: 'Beëindigd',
        grace: 'Beëindigd',
        unreadable: 'Geeft geen toegang',
        uncounted: 'Niet in gebruik, geeft geen toegang',
    } as Record<string, string>,
    graceUntil: 'Toegang tot en met {date}',
    unsure: 'Het toegangsbeleid kan een beëindigde relatie nog even toegang laten geven. Het is niet gelezen, dus deze pagina kan niet zeggen welke.',
    periodUnread: 'Geen geldige periode',
    episode: 'Alleen de episode',
    unread: 'Niet gelezen ({status})',
    unreadPlain: 'Niet gelezen',
    none: 'Op deze dag geldt geen zorgrelatie.',
    noneAtAll: 'Dit dossier heeft geen zorgrelaties.',
    noSubject: 'Dit dossier noemt geen subject, dus het heeft geen zorgrelaties.',
    roles: 'Zorgrollen gebruiken codes van HL7_ParticipationType; het CDR toetst elke code aan de waardenset die het toegangsbeleid bindt.',
    add: 'Zorgrelatie toevoegen',
    addLine:
        'De zorgverlener krijgt toegang tot dit dossier voor de periode die u instelt. De patiënt ziet dit bij het zorgteam.',
    addConfirm: 'Relatie toevoegen',
    cancel: 'Annuleren',
    searchCarer: 'Zoek een persoon, groep of organisatie',
    carerLine: 'Of via een groep waar de zorgverlener bij hoort.',
    provider: 'Zorgaanbieder',
    providerLine: 'De organisatie onder wier zorg de relatie valt.',
    searchProvider: 'Zoek een organisatie',
    unnamed: 'Geen naam',
    chooseRole: 'Kies een rol',
    rolesReading: 'De zorgrollen worden gelezen…',
    rolesUnread: 'De zorgrollen konden niet worden gelezen, dus alleen de algemene rol wordt aangeboden.',
    rolesMissing:
        'De terminologieserver heeft geen zorgrollen, dus alleen de algemene rol wordt aangeboden. Een beheerder laadt daar de waardenset {set}.',
    from: 'Van',
    until: 'Tot en met',
    untilLine: 'Leeg laat het einde over aan het toegangsbeleid.',
    errors: {
        carer: 'Kies een zorgverlener.',
        carerSelf: 'De zorgverlener is het subject van dit dossier.',
        role: 'Kies een zorgrol.',
        provider: 'Kies een zorgaanbieder.',
        from: 'Geef de eerste dag.',
        until: 'De laatste dag ligt voor de eerste.',
        untilNeeded: 'Het toegangsbeleid vraagt om een laatste dag in deze rol.',
        untilRefused: 'Het toegangsbeleid staat deze rol niet zo lang toe. Kies een eerdere laatste dag.',
    } as Record<string, string>,
    refusals: {
        '403': 'Met uw rol mag u geen zorgrelaties aan dit dossier toevoegen.',
        '422': 'Het toegangsbeleid accepteert deze relatie niet.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    care: 'Zorg',
};

/** What the shell says once after a write of this page. */
export const notices: typeof en.notices = {
    careAdded: 'Het CDR heeft de zorgrelatie toegevoegd.',
};
