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
    states: { live: 'Geldig', planned: 'Nog niet geldig', ended: 'Beëindigd' } as Record<string, string>,
    unread: 'Niet gelezen ({status})',
    unreadPlain: 'Niet gelezen',
    none: 'Op deze dag geldt geen zorgrelatie.',
    noneAtAll: 'Dit dossier heeft geen zorgrelaties.',
    noSubject: 'Dit dossier noemt geen subject, dus het heeft geen zorgrelaties.',
    roles: 'Zorgrollen gebruiken codes van HL7_ParticipationType; het CDR toetst elke code aan de waardenset die het toegangsbeleid bindt.',
};
