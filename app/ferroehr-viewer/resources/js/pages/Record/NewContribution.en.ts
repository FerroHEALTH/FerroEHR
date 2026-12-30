// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Record/NewContribution.tsx` in English. */
export const newContribution = {
    title: 'Commit several changes',
    line: 'One contribution: the CDR takes every change or none.',
    back: 'Contributions',
    staged: 'Staged changes',
    stage: 'Stage a change',
    creation: 'New composition',
    version: 'New version of a composition',
    status: 'EHR status',
    none: 'No change is staged yet.',
    changeTypes: { '249': 'Creation', '250': 'Amendment', '251': 'Modification' } as Record<string, string>,
    step: '{name} v{from} to v{to}',
    stepUnnumbered: '{name}, a new version',
    edit: 'Edit {name}',
    editShort: 'Edit',
    remove: 'Remove this change: {name}',
    open: 'Show {name}',
    check: 'Check this change.',
    description: 'Description',
    changeType: 'Change type for the audit',
    commit: { one: 'Commit {count} change', other: 'Commit {count} changes' },
    unstaged: 'A change is open and not staged. Stage it or cancel it before the commit.',
    cancel: 'Cancel',
    composition: 'Composition',
    pickComposition: 'Pick a composition',
    newest: 'The 50 newest compositions of the record.',
    noTemplate: 'This composition names no template, so no form edits it.',
    add: 'Stage this change',
    update: 'Update this change',
    flat: 'FLAT',
    replaces: 'Saves over version {from}. A version someone else replaced meanwhile is refused with 412.',
    replacesUnnumbered: 'A version someone else replaced meanwhile is refused with 412.',
    nothing: 'The form is empty.',
    queryableTo: 'Queryable: {value}',
    modifiableTo: 'Modifiable: {value}',
    namespaceTo: 'Subject namespace: {value}',
    subjectNew: 'A new subject id',
    stale: 'A newer version of one of these was saved since you staged it. Nothing was committed and your changes are kept: remove that change and stage it again.',
    // A contribution the CDR refused for one of its changes.
    oneRefused: 'The CDR refused one of the changes, so it committed none of them.',
    refused: 'The CDR refuses this change: its template or the reference model does not allow it.',
    refusedAt: 'The CDR refuses this change. What is not allowed stands at: {where}.',
    errors: {
        description: 'Say why the record changes.',
        descriptionLength: 'Keep the description under 500 characters.',
        changeType: 'Pick a change type.',
        count: 'Stage at least one change, and at most 20.',
        committer: 'Your account has no name to record as the committer.',
        values: 'The template refuses the composition: check its fields.',
        template: 'This composition names no template, so no form edits it.',
        version: 'This version is no longer the latest. Remove the change and stage it again.',
        territory: 'The site names no territory (site.territory), which every composition records.',
        composer: 'Your account has no name to record as the composer.',
    } as Record<string, string>,
    refusals: {
        '400': 'The CDR could not read the contribution. Nothing was committed.',
        '403': 'The access policy did not let you write one of the changes. It can keep one kind of document from a role, or one record. Nothing was committed.',
        '409': 'The CDR holds something that conflicts with one of the changes. Nothing was committed.',
        '422': 'A template refuses one of the changes. Nothing was committed.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    newContribution: 'Commit several changes',
};

/** What the shell says once after a write of this page. */
export const notices = {
    contributionCommitted: 'The CDR committed every change as one contribution.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        newContribution: typeof newContribution;
    }
    interface PageNav {
        newContribution: string;
    }
}
