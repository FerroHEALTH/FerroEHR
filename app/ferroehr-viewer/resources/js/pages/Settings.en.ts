// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Settings.tsx` in English. */
export const settings = {
    title: 'Settings',
    line: 'The settings the CDR runs with, by section. Secrets are redacted.',
    fromFile: 'From file',
    fromFileLine:
        'Every value comes from ferroehr.toml or its environment and is read-only here. Change the file and restart the CDR to change one.',
    sections: 'Sections',
    key: 'Setting',
    value: 'Value',
    unset: 'Not set',
    empty: 'Empty',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    settings: 'Settings',
};

declare module '@/lang/compose' {
    interface PageMessages {
        settings: typeof settings;
    }
    interface PageNav {
        settings: string;
    }
}
