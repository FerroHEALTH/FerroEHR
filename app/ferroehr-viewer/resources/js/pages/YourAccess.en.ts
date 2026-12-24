// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/YourAccess.tsx` in English. */
export const yourAccess = {
    title: 'Your access',
    line: 'Who you are to the CDR, and what this session may ask of it.',
    see: 'See your access',
    who: 'Signed in',
    name: 'Name',
    unnamed: 'The provider gave no name',
    how: 'How',
    decides: 'Who decides',
    decidesLine: 'The CDR decides every request, by your roles and its access policy.',
    scopesTitle: 'What this session may ask',
    scopesLine: 'A scope limits what may be asked. It gives no right to the answer.',
    account: 'A CDR account has no scopes: the CDR goes by the account’s roles alone.',
    none: 'The provider gave this session no scopes.',
    scope: 'Scope',
    meaning: 'Meaning',
    resource: {
        template: '{acts} {what}',
        composition: '{acts} {what} of {whose}',
        aql: '{acts} {what} over {whose}',
    },
    every: {
        template: 'every template',
        composition: 'every composition',
        aql: 'every query',
    },
    some: {
        template: 'templates named {pattern}',
        composition: 'compositions of template {pattern}',
        aql: 'queries named {pattern}',
    },
    whose: {
        patient: 'the patient you chose',
        user: 'the patients you may see',
        system: 'the whole CDR, without a user',
    },
    acts: { create: 'create', read: 'read', update: 'change', delete: 'delete', search: 'search' },
    readings: {
        launch: 'The viewer was started from another system.',
        launchPatient: 'You are asked to choose a patient when you sign in.',
        launchEpisode: 'You are asked to choose an episode of care when you sign in.',
        identity: 'The viewer may know who you are.',
        renewal: 'The session may be renewed without a new sign-in.',
        unknown: 'The CDR gives this scope no meaning.',
    },
};

/** The page's name in the breadcrumbs and the command menu. */
export const nav = {
    yourAccess: 'Your access',
};

declare module '@/lang/compose' {
    interface PageMessages {
        yourAccess: typeof yourAccess;
    }
    interface PageNav {
        yourAccess: string;
    }
}
