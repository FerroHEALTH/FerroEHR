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
    checkpoint: 'Newest checkpoint',
    checkpointLine: 'Signed {date}. It covers the log up to record {sequence}.',
    noCheckpoint: 'The log has no signed checkpoint yet.',
    sign: 'Sign a checkpoint',
    signRefused: {
        404: 'The log is empty.',
        409: 'The CDR holds no key to sign with, or keeps no access log.',
    } as Record<string, string>,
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
    checkpointSigned: 'The CDR signed a checkpoint of the access log.',
    entryErased: 'The CDR erased the entry.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        accessReview: typeof accessReview;
    }
}
