// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Access/PolicyEdit.tsx` in English. */
export const policyEdit = {
    title: 'Edit the access policy',
    line: 'You see every change before it is committed. The CDR checks the policy and refuses one that breaks its rules.',
    careTitle: 'Care relationship and purpose',
    careLine: 'What every clinical access needs.',
    careRequired: 'Require a care relationship',
    careRequiredLine: 'A professional reads a record only while they care for the patient, or on another ground.',
    grace: 'Access after the relationship ends',
    graceLine: 'Leave empty to end access with the relationship.',
    selfDeclared: 'Longest self-declared relationship',
    selfDeclaredLine: 'Leave empty to refuse a relationship a professional declares for themself.',
    purposeRequired: 'Require a purpose of use',
    purposeRequiredLine: 'An access that declares no purpose is refused.',
    units: { D: 'days', W: 'weeks', M: 'months', Y: 'years' },
    unitOf: 'Unit of: {label}',
    staysAt: 'Now {period}. It stays until you enter another.',
    periodError: 'Enter a whole number of at most five digits, or leave the field empty.',
    groundsTitle: 'Grounds outside the care relationship',
    groundsLine: 'Who may read without a care relationship, for a declared purpose and a stated reason.',
    noGrounds: 'No access is admitted outside the care relationship.',
    everyProfessional: 'Every professional',
    addGround: 'Add a ground',
    addGroundLine: 'Every professional may use it, with one of its purposes and a reason.',
    purposes: 'Purposes of use',
    purposeWords: {
        TREAT: 'Treatment',
        ETREAT: 'Emergency treatment',
        CAREMGT: 'Care management',
        BTG: 'Break the glass',
    } as Record<string, string>,
    emergency: 'Emergency access',
    emergencyLine: 'It overrides the restrictions an emergency may override, and is marked in the access log.',
    addClassification: 'Add a classification',
    addClassificationLine: 'It gives one kind of data its confidentiality.',
    name: 'Name',
    archetype: 'Archetype',
    archetypeLine: 'An archetype id, such as openEHR-EHR-OBSERVATION.example.v1.',
    archetypeEmpty: 'An archetype id. Leave it empty for the whole record.',
    level: 'Confidentiality',
    levelWords: { N: 'Normal', R: 'Restricted', V: 'Very restricted' } as Record<string, string>,
    concealed: 'Levels that read as absent',
    concealedLine: 'A refused record of a ticked level is answered as if it did not exist.',
    addRule: 'Add a rule',
    addRuleLine: 'It holds for every record the controller keeps.',
    addCatalogue: 'Add to the catalogue',
    addCatalogueLine: 'A patient accepts the directive by its identifier.',
    kind: 'Kind',
    kindWords: {
        consent: 'Consent',
        restriction: 'Restriction',
        opt_out: 'Opt-out',
        delegation: 'Delegation',
    } as Record<string, string>,
    effect: 'Effect',
    effectWords: { deny: 'Deny', permit: 'Permit' } as Record<string, string>,
    caller: 'Who',
    callerWords: {
        '': 'Any caller',
        professional: 'Professionals',
        access_service: 'Access services',
        datasubject: 'The patient',
        representative: 'Representatives',
        system: 'Systems',
    } as Record<string, string>,
    operations: 'Operations',
    operationsLine: 'Tick none for every operation.',
    operationWords: { read: 'Read', write: 'Write', export: 'Export', query: 'Query' } as Record<string, string>,
    identifier: 'Identifier',
    identifierLine: 'The policy identifier a consent names, such as an IHE BPPC policy.',
    issuer: 'Issuer',
    emergencyOverride: 'An emergency overrides it',
    emergencyOverrideLine: 'An emergency access is not held by this directive.',
    addRestriction: 'Add a log restriction',
    addRestrictionLine: "What national law withholds from the patient's view of their access log (EHDS Art. 9(3)).",
    accessors: 'Accessors',
    accessorWords: {
        person: 'A person',
        'delegated person': 'A person through a client',
        datasubject: 'The patient',
        representative: 'A representative',
        'external person': 'A person of another organisation',
        organisation: 'An organisation',
        system: 'A system',
    } as Record<string, string>,
    withheld: 'Withheld',
    withheldWords: {
        accessor_party: 'Who it was',
        accessor_provider: 'Their organisation',
        accessor_roles: 'Their roles',
        accessor_groups: 'Their groups',
    } as Record<string, string>,
    ground: 'Legal provision',
    groundLine: 'The law and the article, in words.',
    terminology: 'Terminology',
    terminologyLine: 'The code system that names the provision, such as the European Legislation Identifier.',
    code: 'Code',
    logPeriod: 'Keep each log entry for',
    logPeriodLine: 'Leave empty to keep every entry without end.',
    inUnion: 'The EHDS Regulation applies',
    inUnionLine: 'Each entry is then kept for at least three years (Regulation (EU) 2025/327, Art. 9(2)).',
    add: 'Add',
    cancel: 'Cancel',
    remove: 'Remove',
    removeOf: 'Remove {name}',
    nameOf: '{list}, name of row {number}',
    emergencyOf: 'An emergency overrides {name}',
    rowError: 'Give every row a name and check the values of the rows you added.',
    review: 'Review the change',
    reviewTitle: 'Version {number} of the access policy',
    reviewLine: 'The CDR evaluates it from the next request on.',
    changes: 'Changes',
    unchanged: 'Nothing changed, so there is nothing to commit.',
    back: 'Back to the form',
    commit: 'Commit version {number}',
    stale: 'Another version was committed while you were editing. Look at it before you commit again.',
    reload: 'Load the version in force',
    refusals: {
        '403': 'Committing a policy needs a grant of write_access_policy.',
        '422': "The policy breaks a rule of the CDR, such as a log period under the law's minimum.",
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    policyEdit: 'Edit',
};

/** What the shell says once after a write of this page. */
export const notices = {
    policyCommitted: 'The CDR committed the new version of the access policy.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        policyEdit: typeof policyEdit;
    }
    interface PageNav {
        policyEdit: string;
    }
}
