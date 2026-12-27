// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Access/Review.tsx` in English. */
export const accessReview = {
    title: 'Access log',
    line: 'Every access to every record across the CDR, for the privacy officer. The patient sees the same rows for their own record.',
    caption: 'Accesses to every record',
    integrity: 'Check the log',
    integrityLine:
        'An operator verifies the log against its newest signed checkpoint, and signs a new one, on the server:',
    eraseLine: 'When a law orders an entry gone before its retention ends, an operator erases it there:',
    accesses: 'Accesses',
    emergency: 'Emergency',
    emergencyLine: 'Admitted by an emergency',
    refused: 'Refused',
    refusedLine: 'The CDR gave no data',
    days: 'Days',
    time: 'Time',
    patient: 'Patient',
    ground: 'Ground',
    kinds: {
        role: 'Role',
        'treatment relationship': 'Care relationship',
        agreement: 'Agreement',
        consent: 'Consent',
        permit: 'Data permit',
        justification: 'Justified',
        emergency: 'Emergency',
        'subject of care': 'The patient',
        representation: 'Representation',
        'legal obligation': 'Legal obligation',
    } as Record<string, string>,
    none: 'No accesses match.',
    logged: 'Opening an entry and every search here are logged.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        accessReview: typeof accessReview;
    }
}
