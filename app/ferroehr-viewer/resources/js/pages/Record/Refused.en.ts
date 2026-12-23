// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Record/Refused.tsx` in English. */
export const refused = {
    title: 'You may not read this record',
    line: 'The CDR refused the read, so nothing of the record is shown here. This does not mean that the record is empty.',
    code: 'Refusal: {code}',
    reasons: {
        'refused-no-care-relationship': 'You have no care relationship with this patient.',
        'refused-reason-missing': 'The access policy asks why you open this record.',
        'refused-purpose-missing': 'The access policy asks for a purpose of use, and none was declared.',
        'refused-outside-episode': 'The record lies outside the episodes of care you reach.',
        'refused-consent-required': 'The record needs a consent, and none applies to you.',
        'processing-restricted': 'Processing of this record is restricted (GDPR Art. 18).',
    } as Record<string, string>,
    back: 'Back to the patient list',
};

declare module '@/lang/compose' {
    interface PageMessages {
        refused: typeof refused;
    }
}
