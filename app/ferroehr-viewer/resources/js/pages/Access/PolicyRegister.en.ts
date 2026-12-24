// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Access/PolicyRegister.tsx` in English. */
export const policyRegister = {
    titles: { 'audit-categories': 'Audit categories', 'access-delay': 'Access delay' },
    lines: {
        'audit-categories': 'The EHDS category of each template and archetype, which the access log records.',
        'access-delay': 'How long a new record in these categories is held from the person, under EHDS Art. 3(3).',
    },
    version: 'Version',
    numbered: 'Version {number}',
    committed: 'Committed',
    by: 'By',
    default: 'The default, committed by no one',
    current: 'Current',
    edit: 'Edit',
    enabled: 'Delay',
    on: 'On',
    off: 'Off',
    categories: 'Categories',
    maxDelay: 'Longest delay',
    shipped: 'FerroEHR’s own map',
    shippedOn: 'Applies while this register names no template and no archetype',
    national: 'National categories',
    templates: 'Templates',
    archetypes: 'Archetypes',
    none: 'None',
    noCategory: 'No category',
    versions: 'Versions',
    versionsCaption: 'The versions of this register, newest first',
    show: 'Show',
    showOf: 'Show version {number}',
    document: 'Document',
    documentLine: 'The whole register as JSON. It replaces version {number} and applies on the next request.',
    save: 'Replace the register',
    cancel: 'Cancel',
    json: 'This is not valid JSON.',
    refused: 'The CDR refused this document',
    stale: 'Someone changed the register first',
    again: 'Start again from version {number}',
};

/** The pages' names in the sidebar and the breadcrumbs. */
export const nav = {
    auditCategories: 'Audit categories',
    accessDelay: 'Access delay',
};

export const notices = {
    registerReplaced: 'The CDR replaced the register.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        policyRegister: typeof policyRegister;
    }
    interface PageNav {
        auditCategories: string;
        accessDelay: string;
    }
}
