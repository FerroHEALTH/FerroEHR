// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/ValueSets.tsx` in English. */
export const valueSetList = {
    title: 'Value sets',
    line: 'The value sets the terminology server holds, and the openEHR terminology’s own.',
    from: 'Held by',
    server: 'Terminology server',
    openehr: 'openEHR terminology',
    filter: 'Title starts with',
    search: 'Search',
    caption: 'The value sets, each with its version and the number of its codes',
    set: 'Value set',
    version: 'Version',
    codes: 'Codes',
    unknown: 'unknown',
    none: 'No value set matches.',
    count: { one: '{count} value set', other: '{count} value sets' },
    first: 'First page',
    next: 'Next page',
};

declare module '@/lang/compose' {
    interface PageMessages {
        valueSetList: typeof valueSetList;
    }
}
