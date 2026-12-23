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
        'refused-purpose-missing':
            'The access policy asks for a purpose of use, and none was declared. Choose one in your preferences, or ask your administrator to set one for this viewer.',
        'refused-outside-episode': 'The record lies outside the episodes of care you reach.',
        'refused-consent-required': 'The record needs a consent, and none applies to you.',
        'processing-restricted': 'Processing of this record is restricted (GDPR Art. 18).',
    } as Record<string, string>,
    back: 'Back to the patient list',
    formTitle: 'Open this record on a justification',
    offerLine:
        'To open it for care, give a purpose and a reason. It holds for 15 minutes and for this record alone, and the patient reads your reason in their access log.',
    unavailable: 'The CDR takes no reason here, so the record cannot be opened on one.',
    tried: 'The access policy did not admit the purpose and the reason you gave.',
    purpose: 'Purpose of use',
    purposeError: 'Choose a purpose the CDR accepts.',
    purposes: {
        TREAT: 'Treatment',
        ETREAT: 'Emergency treatment',
        CAREMGT: 'Care management',
        COC: 'Coordination of care',
        BTG: 'Break the glass',
    } as Record<string, string>,
    reason: 'Your reason',
    reasonLine: '1 to {most} characters. The patient reads it.',
    reasonCount: '{count} of {most} characters',
    reasonError: 'Give your reason in 1 to {most} characters, on one line.',
    open: 'Open for 15 minutes',
    accessLog: 'Read its access log',
    cancel: 'Cancel',
};

/** What the shell says once after a write of this page. */
export const notices = {
    justificationEnded: 'You closed the record you opened on a reason.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        refused: typeof refused;
    }
}
