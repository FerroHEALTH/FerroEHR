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
    rule: 'Rule',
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
        templates: 'template {value}',
        archetypes: 'archetype {value}',
        categories: 'category {value}',
        sensitivities: 'sensitivity {value}',
        confidentialities: 'confidentiality {value} or lower',
        origins: 'data from {value}',
        episodes: 'episode {value}',
        role: 'role {value}',
        relationship: 'relationship {value}',
        care_roles: 'care role {value}',
        care_path: 'care path {value}',
        organisation_type: 'organisation type {value}',
        caller_kind: 'caller kind {value}',
    } as Record<string, string>,
    /** The attributes of a scope that are no word and a value. */
    party: 'a named party',
    objects: { one: '{count} named object', other: '{count} named objects' },
    recorded: 'data recorded: {period}',
    and: ' and ',
    or: ' or ',
    everyPurpose: 'Every purpose',
    everyOperation: 'Every operation',
    operationWords: { read: 'Read', write: 'Write', export: 'Export', query: 'Query' } as Record<string, string>,
    operations: 'Operations',
    purposesLabel: 'Purposes',
    exceptions: 'Except',
    except: 'except {exception}',
    undrawn: 'Not shown here',
    attributes: {
        instructed_by: 'who gave the instruction',
        instructed: 'when it was given',
        legal_grounds: 'legal grounds',
        evidence: 'evidence',
        identifiers: 'identifiers',
        links: 'links',
        feeder_audit: 'the audit of its source system',
        details: 'further detail',
        gate_keepers: 'the gate-keepers',
        labels: 'the labels on single objects',
    } as Record<string, string>,
    controllerTitle: 'Set by the controller',
    marked: 'The record is marked {level} since {date}.',
    markedBy: 'The record is marked {level} since {date}, by {name}.',
    levels: { N: 'normal', R: 'restricted', V: 'very restricted' } as Record<string, string>,
    exclusion: 'Exclusion',
    undrawnTitle: 'These settings hold more than the page shows',
    undrawnLine: 'The CDR evaluates these too: {members}. An edit here keeps them.',
    purposes: 'For {purposes}',
    from: 'From {from}',
    until: 'Until {until}',
    span: '{from} to {until}',
    always: 'Always',
    overrides: 'Overrides',
    holds: 'Holds',
    notApplicable: 'Not applicable',
    caption: 'The directives of this record',
    none: 'This record has no directives.',
    otherScheme: 'The settings follow the {scheme} scheme, which the viewer does not read.',
    closed: 'The CDR shows the access settings of a record to its administrator, the person it is about and those the settings name. That is so on every record and says nothing of this one.',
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
    stale: 'Newer settings were committed since this page opened. Open it again.',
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
