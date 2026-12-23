// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Patients/ImportExtract.tsx` in English. */
export const importExtract = {
    title: 'Import EHR Extract',
    line: 'Load a whole record from another openEHR system. The CDR checks every composition against its templates before it commits anything.',
    file: 'EHR Extract file',
    fileLine: 'One EXTRACT holding a whole EHR, in canonical JSON or XML.',
    check: 'Check',
    importCompositions: 'Import {count} compositions',
    cancel: 'Cancel',
    how: 'How the import runs',
    held: 'The CDR already holds this EHR or an EHR for its subject.',
    steps: {
        choose: 'Choose a file',
        chooseLine: 'XML or JSON EHR Extract.',
        check: 'Check',
        checkLine: 'Nothing is written yet.',
        import: 'Import',
        importLine: 'One contribution, all or nothing.',
        done: 'Done',
        doneLine: 'The new record opens; the import is in the audit trail.',
    },
    checked: {
        title: 'Checked before import',
        passed: '{passed} of {total} passed',
        compositions: 'The extract holds {count} compositions.',
        caption: 'What the CDR found when it checked the extract',
        check: 'Check',
        result: 'Result',
        pass: 'Passed',
        fail: 'Failed',
        parses: 'File parses as an EHR Extract',
        refused: 'The CDR refuses the extract',
        notHeld: 'Subject not already in this CDR',
        templates: 'Every template is uploaded',
        missing: '{template} missing',
        valid: 'Every composition passes its template',
        invalid: '{count} fail',
        again: 'The file changed. Check it again before the import.',
    },
    extractErrors: {
        extract: 'Choose an EHR Extract file.',
        format: 'This file is neither JSON nor XML.',
        unread: 'The file could not be read. Choose it again.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    importExtract: 'Import EHR Extract',
};

/** What the shell says once after a write of this page. */
export const notices = {
    extractImported: 'The CDR imported the EHR Extract.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        importExtract: typeof importExtract;
    }
    interface PageNav {
        importExtract: string;
    }
}
