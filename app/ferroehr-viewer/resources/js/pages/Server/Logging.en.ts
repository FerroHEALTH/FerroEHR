// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Server/Logging.tsx` in English. */
export const serverLogging = {
    title: 'Logging',
    line: 'The level the CDR logs at, per module. Raise it while you look into a problem; the lines go to your log stack, without clinical values.',
    levels: 'Log levels',
    reset: 'Reset to configured',
    module: 'Module',
    level: 'Level',
    state: 'State',
    everything: 'Every module',
    configured: 'Configured',
    changed: 'Changed',
    filter: 'Filter',
    filterLine: 'Directives as module=level, separated by commas.',
    filterError: 'The CDR cannot read this filter.',
    boot: 'Configured filter',
    save: 'Apply',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    serverLogging: 'Logging',
};

/** What the shell says once after a write of this page. */
export const notices = {
    filterSaved: 'The CDR logs with the new filter.',
    filterReset: 'The CDR logs with its configured filter again.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        serverLogging: typeof serverLogging;
    }
    interface PageNav {
        serverLogging: string;
    }
}
