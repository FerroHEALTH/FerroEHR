// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Server/Health.tsx` in English. */
export const serverHealth = {
    title: 'Health',
    line: 'Each dependency the CDR needs, as its readiness probe saw it at {time}.',
    checkAgain: 'Check again',
    liveness: 'Liveness',
    answers: 'The CDR answers',
    down: 'The CDR says it is down',
    silent: 'The CDR does not answer',
    refuses: 'The CDR answers {status}',
    unreadable: 'The answer cannot be read',
    ready: 'Ready',
    notReady: 'Not ready',
    passing: (up: number, degraded: number, of: number) =>
        up === of
            ? `All ${String(of)} checks pass`
            : `${String(up)} of ${String(of)} checks pass${degraded > 0 ? `, ${String(degraded)} degraded` : ''}`,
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
