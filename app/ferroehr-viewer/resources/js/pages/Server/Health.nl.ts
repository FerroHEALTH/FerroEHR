// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Health.en';

/** The words of `pages/Server/Health.tsx` in Dutch. */
export const serverHealth: typeof en.serverHealth = {
    title: 'Gezondheid',
    line: 'Elke afhankelijkheid van het CDR, zoals de gereedheidscontrole die om {time} zag.',
    checkAgain: 'Opnieuw controleren',
    liveness: 'Bereikbaarheid',
    answers: 'Het CDR antwoordt',
    silent: 'Het CDR antwoordt niet',
    ready: 'Gereed',
    notReady: 'Niet gereed',
    passing: (n: number, of: number) =>
        n === of ? `Alle ${String(of)} controles slagen` : `${String(n)} van ${String(of)} controles slagen`,
    phase: 'Fase',
    check: 'Controle',
    detail: 'Detail',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    serverHealth: 'Gezondheid',
};
