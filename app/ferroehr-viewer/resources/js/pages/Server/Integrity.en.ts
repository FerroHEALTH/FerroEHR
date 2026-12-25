// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Server/Integrity.tsx` in English. */
export const serverIntegrity = {
    title: 'Integrity',
    line: 'Each stored version, its body compared with the rows the query engine reads.',
    scope: 'Scope',
    everything: 'Everything',
    oneEhr: 'One EHR',
    ehr: 'EHR id',
    ehrError: 'Write an EHR id, a UUID.',
    verify: 'Verify now',
    result: 'Result',
    notRun: 'No check has run on this page yet.',
    passed: 'Passed',
    failed: 'Mismatches found',
    running: 'Checking',
    stopped: 'Stopped',
    stoppedLine:
        'The check stopped before its end. It says nothing of the versions it did not reach, so run it again. The log of the CDR may say why.',
    nothing: 'Nothing to check',
    nothingLine: 'The CDR holds no version in this scope. Look at the EHR id again if you gave one.',
    checked: 'Versions checked',
    withBody: 'With a body',
    took: 'Took',
    mismatches: 'Mismatches',
    object: 'Versioned object',
    version: 'Version',
    kind: 'Kind',
    defect: 'Defect',
    truncated: (shown: number, total: number) => `Showing ${String(shown)} of ${String(total)}; the CDR logs each one.`,
    note: 'A failed check names each version whose two copies disagree; the CDR keeps serving reads.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    serverIntegrity: 'Integrity',
};

declare module '@/lang/compose' {
    interface PageMessages {
        serverIntegrity: typeof serverIntegrity;
    }
    interface PageNav {
        serverIntegrity: string;
    }
}
