// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Server/Health.tsx` in English. */
export const serverHealth = {
    title: 'Health',
    line: 'Each dependency the CDR needs, as its readiness probe saw it at {time}.',
    checkAgain: 'Check again',
    liveness: 'Liveness',
    answers: 'The CDR answers',
    silent: 'The CDR does not answer',
    ready: 'Ready',
    notReady: 'Not ready',
    passing: (n: number, of: number) =>
        n === of ? `All ${String(of)} checks pass` : `${String(n)} of ${String(of)} checks pass`,
    phase: 'Phase',
    check: 'Check',
    detail: 'Detail',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    serverHealth: 'Health',
};

declare module '@/lang/compose' {
    interface PageMessages {
        serverHealth: typeof serverHealth;
    }
    interface PageNav {
        serverHealth: string;
    }
}
