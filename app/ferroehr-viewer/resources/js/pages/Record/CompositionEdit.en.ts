// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Record/CompositionEdit.tsx` in English. */
export const compositionEdit = {
    title: 'Edit {name} as a new version',
    back: '{name}',
    template: 'Template',
    savesAs: 'Saves as',
    version: 'Version {next}',
    replaces: 'Replaces',
    changeType: 'Change type',
    changeTypes: { '250': 'Amendment', '251': 'Modification' } as Record<string, string>,
    changeTypeLine: 'An amendment corrects the version; a modification changes what it records.',
    lifecycle: 'State of the new version',
    lifecycles: { '532': 'Complete', '553': 'Incomplete (draft)', '800': 'Inactive', '801': 'Abandoned' } as Record<
        string,
        string
    >,
    lifecycleKept: 'The version you edit is: {state}.',
    lifecycleAsked: 'The version you edit is: {state}. A new version cannot stay so, so pick its state.',
    lifecycleUnknown: 'not known',
    lifecycleNone: 'not picked yet',
    pickLifecycle: 'Pick a state',
    reason: 'Reason for the change',
    reasonLine: 'Required. Shown in the version history.',
    note: 'The CDR validates the version against the template. If someone saved a newer version meanwhile, it refuses with 412 and keeps your input.',
    save: 'Save version {next}',
    saveNew: 'Save the new version',
    cancel: 'Cancel',
    noTemplate: 'This version names no template, so no form edits it.',
    notOpened: 'The form cannot show everything this version holds, so it does not edit it.',
    stale: 'A newer version was saved since this form opened. Your input is kept: open the latest version to edit it.',
    errors: {
        changeType: 'Pick a change type.',
        lifecycle: 'Pick the state of the new version.',
        reason: 'Say why the composition changes.',
        reasonLength: 'Keep the reason under 500 characters.',
        reasonText: 'The reason takes letters without accents, digits and punctuation, and no double quote.',
        template: 'This version names no template, so no form edits it.',
        unknown: 'The form named a field the template does not have.',
        composition: 'These values give no valid composition. Check the fields you cleared.',
        unplaced: 'The form cannot tell where a change belongs in the stored composition, so it saved nothing.',
        unopened: 'The form cannot show everything this version holds, so it saved nothing.',
    } as Record<string, string>,
    refusals: {
        '400': 'The CDR could not read the version.',
        '403': 'The access policy did not let you write this. It can keep one kind of document from a role, or one record.',
        '409': 'The CDR holds a version that conflicts with this one.',
        '422': 'The template refuses the version: check the fields against it.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    editComposition: 'Edit as a new version',
};

/** What the shell says once after a write of this page. */
export const notices = {
    compositionSaved: 'The CDR saved the new version of the composition.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        compositionEdit: typeof compositionEdit;
    }
    interface PageNav {
        editComposition: string;
    }
}
