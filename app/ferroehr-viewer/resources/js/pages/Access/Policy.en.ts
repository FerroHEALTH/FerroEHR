// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Access/Policy.tsx` in English. */
export const accessPolicy = {
    title: 'Access policy',
    edit: 'Edit policy',
    versions: 'Versions',
    line: 'Who may read and write which records, and on what grounds. The CDR evaluates this policy on every request.',
    none: 'No access policy is committed, so the CDR tightens nothing beyond each role.',
    version: 'Policy version',
    committed: 'Committed {date}',
    committedBy: 'Committed {date} by {name}',
    care: 'Care relationship',
    required: 'Required',
    notRequired: 'Not required',
    grace: 'Admits access {period} after it ends',
    noGrace: 'Ends when the relationship ends',
    purpose: 'Purpose of use',
    purposeLine: 'Declared with every clinical access',
    purposeOpenLine: 'A clinical access may leave it out',
    groundsTitle: 'Grounds for access',
    groundsLine: 'The care relationship, and the grounds that admit a caller outside it with a stated reason.',
    ground: 'Ground',
    who: 'Who',
    purposes: 'Purposes',
    careGround: 'Care relationship',
    careWho: 'Members of the care team',
    carePurposes: 'Treatment, emergency treatment and care management',
    justified: 'Justified access',
    emergency: 'Emergency',
    overrides: 'Overrides restrictions',
    anyone: 'Any caller',
    selfDeclared: 'A professional may declare a care relationship for at most {period}.',
    noSelfDeclared: 'A self-declared care relationship is refused.',
    classificationsTitle: 'Classifications',
    classificationsLine: 'The rules that label kinds of data with their sensitivity.',
    classification: 'Classification',
    data: 'Data',
    labels: 'Labels',
    noClassifications: 'The policy labels no kind of data.',
    concealed: 'A refused record marked {levels} reads as absent.',
    noConcealed: 'Every refused record reads as forbidden.',
    rulesTitle: 'Rules',
    rulesLine: "The controller's rules for every EHR it keeps.",
    noRules: 'The policy lays down no rule.',
    catalogueTitle: 'Catalogue',
    catalogueLine: 'Directives a patient can accept by their identifier, such as a consent choice.',
    noCatalogue: 'The catalogue holds no directive.',
    directive: 'Directive',
    kind: 'Kind',
    effect: 'Effect',
    emergencyOverride: 'Emergency overrides',
    yes: 'Yes',
    no: 'No',
    logTitle: 'Access log',
    logLine: "What the patient's view of their access log withholds, by national law.",
    noRestrictions: "The patient's view withholds nothing.",
    restriction: 'Restriction',
    accessors: 'Accessors',
    withheld: 'Withheld',
    legalGround: 'Legal ground',
    logKept: 'The access log keeps each entry for {period}.',
    logForever: 'The access log keeps every entry without end.',
    floors: 'The law requires at least {bounds}.',
    ceilings: 'The law allows at most {bounds}.',
    inUnion: 'The controller declares that the EHDS Regulation binds it.',
    undrawnTitle: 'This version holds more than the page shows',
    undrawn: 'The CDR evaluates these too: {members}. An edit keeps them.',
    undrawnPast: 'It also holds: {members}.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    policy: 'Policy',
};

declare module '@/lang/compose' {
    interface PageMessages {
        accessPolicy: typeof accessPolicy;
    }
    interface PageNav {
        policy: string;
    }
}
