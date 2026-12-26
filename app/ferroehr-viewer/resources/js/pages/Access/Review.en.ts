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
    erase: 'Erase',
    eraseEntry: 'Erase the entry of {date}',
    eraseTitle: 'Erase this entry?',
    eraseLine:
        'Only when a law orders it before the entry’s retention ends. The entry of {date} by {who} goes for good. The log keeps when it was recorded, when it was removed and the ground.',
    eraseConfirm: 'Erase the entry',
    law: 'Law',
    lawLine: 'Its European Legislation Identifier, such as http://data.europa.eu/eli/reg/2016/679/oj.',
    lawError: 'Name the law, without spaces.',
    provision: 'Provision',
    provisionLine: 'Its code within the law, such as art_17.par_1.pnt_e.',
    provisionError: 'Name the provision, without spaces.',
    words: 'Ground in words',
    wordsLine: 'The log shows these words, so name no patient.',
    wordsError: 'Say the ground in at most 500 characters.',
    uidError: 'The entry is not named. Close this and choose it again.',
    eraseRefused: {
        404: 'The log holds no such entry.',
        409: 'The entry was removed before, or the CDR keeps no access log.',
    } as Record<string, string>,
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

export const notices = {
    entryErased: 'The CDR erased the entry.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        accessReview: typeof accessReview;
    }
}
