// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/TerminologyHierarchy.tsx` in English. */
export const hierarchy = {
    title: 'Hierarchy',
    line: "Walk a code's parents and children, and test whether one code falls under another.",
    code: 'Code',
    open: 'Open',
    around: 'Around {code}',
    noText: 'No term',
    noParents: 'Nothing stands above this concept.',
    noChildren: 'Nothing stands below this concept.',
    more: { one: '{count} more child', other: '{count} more children' },
    test: 'Test subsumption',
    codeA: 'Code A',
    codeB: 'Code B',
    run: 'Test',
    relations: {
        same: 'A and B are the same code.',
        below: 'A is subsumed by B. An AQL MATCHES on the expansion of B (TERMINOLOGY) finds records coded A; one on B alone does not.',
        above: 'B is subsumed by A. An AQL MATCHES on the expansion of A (TERMINOLOGY) finds records coded B; one on A alone does not.',
        neither: 'Neither code falls under the other.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    hierarchy: 'Hierarchy',
};

declare module '@/lang/compose' {
    interface PageMessages {
        hierarchy: typeof hierarchy;
    }
    interface PageNav {
        hierarchy: string;
    }
}
