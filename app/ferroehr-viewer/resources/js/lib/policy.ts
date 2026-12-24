// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { AccessDirective, Commit, ScopeFacet } from '@/types/view';

/** Where the access policy's pages are. */
export const POLICY = '/access-policy';

/** A legal bound on the log's retention (`views::access_policy::Bound`). */
export type Bound = { period: string; ground: string };

/** One version of the policy (`views::access_policy::Policy`). */
export type Policy = {
    name: string;
    uid: string;
    number: number | null;
    commit: Commit;
    care: { required: boolean; grace: string | null; purposes: string[]; selfDeclared: string | null };
    purposeRequired: boolean;
    grounds: { purposes: string[]; emergency: boolean; names: ScopeFacet[][] }[];
    classifications: { name: string; data: ScopeFacet[]; labels: string[] }[];
    concealed: string[];
    concealedCodes: string[];
    rules: AccessDirective[];
    catalogue: AccessDirective[];
    logRestrictions: { name: string; accessors: string[]; withheld: string[]; grounds: string[] }[];
    logRetention: { inUnion: boolean; period: string | null; floors: Bound[]; ceilings: Bound[] } | null;
    undrawn: string[];
};

/** One attribute and its value (`views::policy_changes::Line`). */
export type ChangeLine = { attribute: string; value: string };

/** One member, or one item of it, that differs (`views::policy_changes::Change`). */
export type PolicyChange = {
    member: string;
    item: string | null;
    was: ChangeLine[];
    now: ChangeLine[];
    other: boolean;
};

/** One committed version (`views::access_policy::VersionRow`). */
export type VersionRow = { number: number | null; live: boolean; commit: Commit; changes: PolicyChange[] | null };

/** A justification as the form posts it (`handlers::access_policy_edit::JustificationInput`). */
export type JustificationRow = { kept?: number; emergency: boolean; purposes: string[] };

/** A classification as the form posts it (`ClassificationInput`). */
export type ClassificationRow = { kept?: number; name: string; archetype: string; level: string };

/** A rule or a catalogue directive as the form posts it (`DirectiveInput`). */
export type DirectiveRow = {
    kept?: number;
    name: string;
    emergency: boolean;
    kind: string;
    effect: string;
    caller: string;
    operations: string[];
    archetype: string;
    issuer: string;
    identifier: string;
};

/** A log restriction as the form posts it (`RestrictionInput`). */
export type RestrictionRow = {
    kept?: number;
    name: string;
    accessors: string[];
    withheld: string[];
    ground: string;
    terminology: string;
    code: string;
};

/** The next version of the policy as the form posts it (`PolicyInput`). */
export type PolicyForm = {
    version: string;
    careRequired: boolean;
    grace: string;
    selfDeclared: string;
    purposeRequired: boolean;
    justifications: JustificationRow[];
    classifications: ClassificationRow[];
    concealed: string[];
    rules: DirectiveRow[];
    catalogue: DirectiveRow[];
    restrictions: RestrictionRow[];
    inUnion: boolean;
    logPeriod: string;
};

/** The codes the form offers for an added item (`handlers::access_policy_edit::Choices`). */
export type PolicyChoices = Record<
    'purposes' | 'levels' | 'callers' | 'operations' | 'kinds' | 'accessors' | 'withheld',
    string[]
>;

/** A directive row with nothing filled in. */
export const blankDirective: DirectiveRow = {
    name: '',
    emergency: false,
    kind: '',
    effect: 'deny',
    caller: '',
    operations: [],
    archetype: '',
    issuer: '',
    identifier: '',
};

/** The form over `policy`, every item kept as it is stored. */
export function formOf(policy: Policy): PolicyForm {
    const kept = (rows: AccessDirective[]) =>
        rows.map((row, place) => ({
            ...blankDirective,
            kept: place,
            name: row.name,
            emergency: row.emergency,
        }));
    return {
        version: policy.uid,
        careRequired: policy.care.required,
        grace: policy.care.grace ?? '',
        selfDeclared: policy.care.selfDeclared ?? '',
        purposeRequired: policy.purposeRequired,
        justifications: policy.grounds.map((_, place) => ({ kept: place, emergency: false, purposes: [] })),
        classifications: policy.classifications.map((row, place) => ({
            kept: place,
            name: row.name,
            archetype: '',
            level: '',
        })),
        concealed: policy.concealedCodes,
        rules: kept(policy.rules),
        catalogue: kept(policy.catalogue),
        restrictions: policy.logRestrictions.map((row, place) => ({
            kept: place,
            name: row.name,
            accessors: [],
            withheld: [],
            ground: '',
            terminology: '',
            code: '',
        })),
        inUnion: policy.logRetention?.inUnion ?? false,
        logPeriod: policy.logRetention?.period ?? '',
    };
}
