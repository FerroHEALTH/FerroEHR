// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/ValueSet.tsx` in English. */
export const valueSet = {
    version: 'version {version}',
    count: { one: '{count} code', other: '{count} codes' },
    copyUrl: 'Copy URL',
    copyId: 'Copy id',
    codes: 'Codes',
    code: 'Code',
    display: 'Display',
    noDisplay: 'No display text',
    none: 'This value set holds no codes.',
    validate: 'Validate a code',
    system: 'Code system',
    check: 'Check',
    held: 'In this value set',
    notHeld: 'Not in this value set',
};

/** The names of the page's group and of the value sets in the breadcrumbs. */
export const nav = {
    terminology: 'Terminology',
    valueSets: 'Value sets',
};

declare module '@/lang/compose' {
    interface PageMessages {
        valueSet: typeof valueSet;
    }
    interface PageNav {
        terminology: string;
        valueSets: string;
    }
}
