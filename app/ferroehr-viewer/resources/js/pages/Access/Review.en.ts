// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Access/Review.tsx` in English. */
export const accessReview = {
    title: 'Access log',
    line: 'Every access to every record across the CDR, for the privacy officer. The patient sees the same rows for their own record.',
    caption: 'Accesses to every record',
    verify: 'Verify the chain',
    intact: 'The access log is intact',
    intactLine: 'Every entry matches the chain and the checkpoint sealed {date}.',
    damaged: 'The access log does not verify',
    damagedLine:
        "An entry, the chain or the checkpoint sealed {date} was changed. The CDR's verification names each one.",
    unsealed: 'The access log has no checkpoint',
    unsealedLine: 'Without a signed checkpoint there is nothing to verify the log against.',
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
