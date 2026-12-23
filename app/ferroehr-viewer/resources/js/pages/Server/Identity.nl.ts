// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Identity.en';

/** The words of `pages/Server/Identity.tsx` in Dutch. */
export const serverIdentity: typeof en.serverIdentity = {
    title: 'Identiteitsfeed',
    line: 'Identiteitsupdates uit de patiëntindex die het CDR weigerde, elk bewaard tot u ze opnieuw probeert of afhandelt.',
    none: 'Het CDR bewaart geen geweigerd identiteitsbericht.',
    waiting: 'Wacht op beoordeling',
    received: 'Ontvangen',
    reason: 'Reden',
    attempts: 'Pogingen',
    splits: 'Gesplitst gehouden',
    splitCount: (identifiers: number, subjects: number) =>
        `${identifiers === 1 ? '1 identificatie' : `${String(identifiers)} identificaties`}, ${subjects === 1 ? '1 persoon' : `${String(subjects)} personen`}`,
    retry: 'Opnieuw',
    settle: 'Afhandelen…',
    settleTitle: 'Dit bericht afhandelen',
    settleLine: 'Het bericht sluit zonder toepassing. Er wordt geen identiteit voor gekozen.',
    decision: 'Besluit',
    discard: 'Verwerpen, splitsingen houden',
    liftSplits: 'Splitsingen opheffen',
    why: 'Reden',
    whyError: 'Schrijf waarom, in hoogstens 1000 tekens.',
    confirm: 'Afhandelen',
    note: 'Een samenvoeging verplaatst nooit zelf composities tussen EPD’s; een beheerder beslist wanneer beide personen een dossier hebben.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    serverIdentity: 'Identiteitsfeed',
};

/** What the shell says once after a write of this page. */
export const notices: typeof en.notices = {
    messageRetried: 'Het CDR past het bericht opnieuw toe.',
    messageSettled: 'Het bericht is afgehandeld.',
};
