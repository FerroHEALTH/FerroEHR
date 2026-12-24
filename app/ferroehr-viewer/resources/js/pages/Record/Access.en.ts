// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Record/Access.tsx` and `pages/Record/AccessEdit.tsx` in English. */
export const access = {
    tab: 'Access',
    title: 'Access',
    line: "The person's consents, opt-outs, restrictions and accepted directives (EHR_ACCESS, EHDS Art. 8). An administrator commits new settings on the person's instruction.",
    directives: 'Directives',
    versionLine: 'Version {number}, {date}, {committer}',
    defaultLine: 'Where no directive applies: {default}',
    defaults: {
        open: 'open to the callers the other layers admit',
        restricted: 'only callers a permit, a gate-keeper or a care relationship names',
        consent_required: 'only callers a permit names',
    } as Record<string, string>,
    directive: 'Directive',
    kind: 'Kind',
    effect: 'Effect',
    covers: 'Covers',
    names: 'Names',
    period: 'Period',
    emergency: 'Emergency',
    kinds: {
        consent: 'Consent',
        restriction: 'Restriction',
        opt_out: 'Opt-out',
        delegation: 'Delegation',
        controller_rule: 'Controller rule',
        exclusion: 'Exclusion',
    } as Record<string, string>,
    effects: { permit: 'Permit', deny: 'Deny' } as Record<string, string>,
    wholeRecord: 'Whole record',
    everyone: 'Everyone it binds',
    facets: {
        templates: 'Templates',
        archetypes: 'Archetypes',
        categories: 'Categories',
        sensitivities: 'Sensitivities',
        confidentialities: 'Confidentiality',
        objects: 'Named objects',
        episodes: 'Episodes',
        party: 'A named party',
        role: 'Role',
        relationship: 'Relationship',
        care_roles: 'Care roles',
        care_path: 'Care path',
        organisation_type: 'Organisation type',
        caller_kind: 'Caller kind',
    } as Record<string, string>,
    purposes: 'For {purposes}',
    from: 'From {from}',
    span: '{from} to {until}',
    always: 'Always',
    overrides: 'Overrides',
    holds: 'Holds',
    notApplicable: 'Not applicable',
    caption: 'The directives of this record',
    none: 'This record has no directives.',
    otherScheme: 'The settings follow the {scheme} scheme, which the viewer does not read.',
    noSettings: 'This record has no access settings.',
    edit: 'Edit settings',
    editTitle: 'Commit new access settings',
    editLine: "Record the person's instruction. The new settings apply to the next request.",
    nameOf: 'Name of directive {number}',
    emergencyOf: 'An emergency overrides directive {number}',
    remove: 'Remove',
    removeOf: 'Remove directive {number}',
    addDirective: 'Add a directive',
    addTitle: 'Add a directive',
    addLine: 'The directive covers the whole record and binds everyone.',
    name: 'Name',
    fromDay: 'From',
    untilDay: 'Until',
    emergencyOverrides: 'An emergency overrides it',
    add: 'Add',
    note: 'Note',
    commit: 'Commit version {number}',
    commitNew: 'Commit',
    cancel: 'Cancel',
    stale: 'Someone committed newer settings since this page opened. Open it again.',
    schemeError: 'The settings follow a scheme the viewer does not change.',
    lifecycleError: 'These settings are inactive or abandoned, and this form cannot bring them back into use.',
    directiveErrors: {
        name: 'Give every directive a name.',
        kind: 'Choose a consent, restriction, opt-out or delegation.',
        effect: 'A restriction and an opt-out deny.',
        period: 'The period ends before it starts.',
        kept: 'A directive changed since this page opened. Open it again.',
    } as Record<string, string>,
    reasonErrors: {
        reason: 'Say why the settings change.',
        reasonLength: 'Keep the note under 500 characters.',
        reasonText: 'The note takes letters without accents, digits and punctuation, and no double quote.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    access: 'Access',
    accessEdit: 'Edit access settings',
};

/** What the shell says once after a write of this page. */
export const notices = {
    accessSaved: 'The CDR saved the new version of the access settings.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        access: typeof access;
    }
    interface PageNav {
        access: string;
        accessEdit: string;
    }
}
