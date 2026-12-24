// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Template.tsx` in English. */
export const template = {
    views: 'Template views',
    tree: 'Tree',
    web: 'Web template',
    source: 'Source',
    compositionsTab: 'Compositions',
    adl14: 'ADL 1.4 operational template',
    adl2: 'ADL 2 operational template',
    archetypes: '{count} archetypes',
    compositions: '{count} compositions you may read',
    uploaded: 'uploaded {date}',
    downloadOpt: 'Download OPT',
    downloadSource: 'Download source',
    adl2NoWeb: 'The CDR serves a web template for an ADL 1.4 template only. The Source tab shows this template.',
    treeLabel: 'The nodes of the template',
    nodeLine: '{rm} · occurrences {occurrences}',
    aqlPath: 'AQL path',
    flatPath: 'FLAT path',
    constraint: 'Constraint',
    noConstraint: 'No value constraint',
    to: 'to',
    copyPath: 'Copy path',
    webLine:
        'The web template is the template flattened for forms and the FLAT format. Each path below is a key a FLAT composition uses.',
    webCaption: 'The FLAT paths of the template',
    noPaths: 'This template holds no node a composition fills.',
    type: 'Type',
    occurs: 'Occurs',
    unitOrValues: 'Unit or values',
    code: '{count} code',
    codes: '{count} codes',
    freeText: 'free text',
    json: 'JSON',
    format: 'Source format',
    opt: 'OPT (XML)',
    adl2Source: 'ADL 2 (adlt)',
    sourceFacts: '{size} KB · sha256 {digest}',
    copySource: 'Copy',
    build: 'Build a query',
    useInBuild: 'Use in Build',
    example: 'Download an example composition',
    delete: 'Delete template…',
    deleteTitle: 'Delete {id}?',
    deleteLine:
        'The CDR no longer validates a composition against this template. It refuses the deletion while a composition uses the template.',
    deleteConfirm: 'Delete template',
    deleteType: 'Type the template id:',
    deleteRole: "Needs the CDR's admin API and ADMIN role.",
    deleteStatus: {
        '404': 'The CDR holds no such template any more.',
        '405': 'The admin API of this CDR is off.',
        '409': 'A composition uses this template, so the CDR keeps it.',
    } as Record<string, string>,
};

/** What the shell says once after a write of the page. */
export const notices = {
    templateDeleted: 'The CDR deleted the template.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        template: typeof template;
    }
}
