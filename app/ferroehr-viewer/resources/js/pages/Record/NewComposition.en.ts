// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Record/NewComposition.tsx` in English. */
export const newComposition = {
    title: 'New composition',
    back: 'Compositions',
    template: 'Template',
    pickTemplate: 'Pick a template',
    templateLine: 'The form is built from the template.',
    noTemplate: 'Pick a template to build the form from.',
    start: 'Start time',
    setting: 'Setting',
    pickSetting: 'Pick a setting',
    composer: 'Composer',
    facility: 'Facility',
    language: 'Language',
    unknown: 'Not set',
    note: 'Fields marked by the template as required must be filled. The CDR validates the composition against the template.',
    commit: 'Commit composition',
    cancel: 'Cancel',
    errors: {
        template: 'Pick a template.',
        start: 'Enter the start time.',
        setting: 'Pick a setting.',
        territory: 'The site names no territory (site.territory), which every composition records.',
        composer: 'Your account has no name to record as the composer.',
        unknown: 'The form named a field the template does not have.',
    } as Record<string, string>,
    refusals: {
        '400': 'The CDR could not read the composition.',
        '403': 'The access policy did not let you write this. It can keep one kind of document from a role, or one record.',
        '409': 'The CDR holds a composition that conflicts with this one.',
        '422': 'The template refuses the composition: check the fields against it.',
    } as Record<string, string>,
    settings: {
        '225': 'Home',
        '227': 'Emergency care',
        '228': 'Primary medical care',
        '229': 'Primary nursing care',
        '230': 'Primary allied health care',
        '231': 'Midwifery care',
        '232': 'Secondary medical care',
        '233': 'Secondary nursing care',
        '234': 'Secondary allied health care',
        '235': 'Complementary health care',
        '236': 'Dental care',
        '237': 'Nursing home care',
        '802': 'Mental healthcare',
        '238': 'Other care',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    newComposition: 'New composition',
};

/** What the shell says once after a write of this page. */
export const notices = {
    compositionCreated: 'The CDR committed the composition.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        newComposition: typeof newComposition;
    }
    interface PageNav {
        newComposition: string;
    }
}
