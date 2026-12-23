// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Record/Tags.tsx` in English. */
export const tags = {
    tab: 'Tags',
    title: 'Tags',
    line: 'Every tag in this record, on a composition or on the EHR status. A tag stays across versions and commits no version.',
    caption: 'The item tags of this record',
    filter: 'Filter by key or value',
    tagged: 'Tagged object',
    key: 'Key',
    value: 'Value',
    on: 'On',
    object: 'Object',
    path: 'Path',
    kinds: { composition: 'Composition', ehrStatus: 'EHR status', directory: 'Directory', unknown: 'Other object' },
    version: '{name} v{number}',
    unnamed: 'A composition',
    clear: 'Clear filters',
    none: 'This record has no tags.',
    noMatch: 'No tag matches the filter.',
    set: 'Set a tag',
    dialogLine: 'A tag is a key and a value on one composition or the EHR status. It commits no version.',
    target: 'On',
    keyLine: 'Letters, digits, dot and hyphen.',
    cancel: 'Cancel',
    submit: 'Set tag',
    remove: 'Remove tag',
    removeTitle: 'Remove the tag {key}?',
    removeLine: 'Every tag under this key on {object} goes. A tag commits no version, so no version keeps it.',
    removeConfirm: 'Remove',
    errors: {
        on: 'Choose what the tag is on.',
        key: 'Enter a key.',
        keyLength: 'A key is at most 100 characters.',
        keyText: 'A key takes letters, digits, dot and hyphen.',
        valueLength: 'A value is at most 500 characters.',
        target: 'The tag names no object the CDR knows.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    tags: 'Tags',
};

/** What the shell says once after a write of this page. */
export const notices = {
    tagRemoved: 'The CDR removed the tag.',
    tagSet: 'The CDR set the tag.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        tags: typeof tags;
    }
    interface PageNav {
        tags: string;
    }
}
