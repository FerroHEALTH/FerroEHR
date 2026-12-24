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
    down: 'Het CDR meldt dat het niet werkt',
    silent: 'Het CDR antwoordt niet',
    refuses: 'Het CDR antwoordt {status}',
    unreadable: 'Het antwoord is niet te lezen',
    ready: 'Gereed',
    notReady: 'Niet gereed',
    passing: (up: number, degraded: number, of: number) =>
        up === of
            ? `Alle ${String(of)} controles slagen`
            : `${String(up)} van ${String(of)} controles slagen${degraded > 0 ? `, ${String(degraded)} verminderd` : ''}`,
    phase: 'Fase',
    check: 'Controle',
    detail: 'Detail',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    serverHealth: 'Gezondheid',
};
