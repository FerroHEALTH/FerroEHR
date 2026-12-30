// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Patients/ImportExtract.tsx` in English. */
export const importExtract = {
    title: 'Import EHR Extract',
    line: 'Load a whole record from another openEHR system. The viewer first looks whether the CDR can take it.',
    file: 'EHR Extract file',
    fileLine: 'One EXTRACT holding a whole EHR, in canonical JSON or XML.',
    check: 'Check',
    importCompositions: { one: 'Import {count} composition version', other: 'Import {count} composition versions' },
    importNothing: 'Import',
    cancel: 'Cancel',
    how: 'How the import runs',
    held: 'This EHR id cannot be used, or the CDR already holds an EHR for its subject.',
    steps: {
        choose: 'Choose a file',
        chooseLine: 'XML or JSON EHR Extract.',
        check: 'Check',
        checkLine: 'Nothing is written yet.',
        import: 'Import',
        importLine:
            'One contribution, all or nothing. The CDR says here whether every composition passes its template. One that does not pass is stored as well.',
        done: 'Done',
        doneLine: 'The new record opens; the import is in the audit trail.',
    },
    checked: {
        title: 'Checked before import',
        passed: '{passed} of {total} passed',
        compositions: {
            one: 'The extract holds {count} composition version.',
            other: 'The extract holds {count} composition versions.',
        },
        unread: 'This file is no EHR Extract of a whole EHR.',
        caption: 'What the check of the extract found',
        check: 'Check',
        result: 'Result',
        pass: 'Passed',
        fail: 'Failed',
        unchecked: 'Not checked',
        parses: 'File parses as an EHR Extract',
        notHeld: 'Subject not already in this CDR',
        templates: 'Every template is uploaded',
        missing: '{template} missing',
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
    extractImportedUnchecked:
        'The CDR imported the EHR Extract. Some compositions in it did not pass a template or hold codes nobody checked.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        importExtract: typeof importExtract;
    }
    interface PageNav {
        importExtract: string;
    }
}
