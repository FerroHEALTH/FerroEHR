// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Access/PolicyVersions.tsx` and `PolicyVersion.tsx` in English. */
export const policyVersions = {
    title: 'Access policy versions',
    line: 'Every committed version of the access policy. A version is never changed; the CDR always evaluates the latest.',
    edit: 'Edit policy',
    none: 'No access policy is committed.',
    version: 'Version',
    numbered: 'Version {number}',
    live: 'In force',
    committed: 'Committed',
    by: 'By',
    changed: 'Changed',
    first: 'The first version',
    same: 'Nothing differs from the version before.',
    compare: 'Compare',
    compareOf: 'Compare version {number} with the one before',
    changesOf: 'What version {number} changed',
    titleOf: 'Access policy, version {number}',
    liveLine: 'The version the CDR evaluates on every request.',
    pastLine: 'A past version, as it was committed. The CDR no longer evaluates it.',
    removed: 'Removed:',
    added: 'Added:',
    other: 'Details this page does not write out differ too.',
    yes: 'yes',
    no: 'no',
    members: {
        name: 'Name',
        care_relationship_required: 'Care relationship required',
        relationship_grace: 'Access after a care relationship ends',
        self_declared_care: 'Self-declared care relationship',
        care_purposes: 'Purposes of a care relationship',
        purpose_required: 'Purpose of use required',
        justifications: 'Ground',
        classifications: 'Classification',
        concealed_confidentialities: 'Levels that read as absent',
        rules: 'Rule',
        catalogue: 'Catalogue',
        log_restrictions: 'Log restriction',
        log_retention: 'Log retention',
        relationship_validity: 'Periods of care relationships',
        relationship_writers: 'Writers of care relationships',
        conflict_rules: 'Conflict of interest',
        value_sets: 'Value set',
        time_zone: 'Time zone',
        caseload: 'Caseload',
        episode_shared: 'Data shared across episodes',
        team_targets: 'Care teams',
        attested_care: 'Agreements that attest care',
        controller: 'Controller',
        details: 'Details',
    } as Record<string, string>,
};

declare module '@/lang/compose' {
    interface PageMessages {
        policyVersions: typeof policyVersions;
    }
}
