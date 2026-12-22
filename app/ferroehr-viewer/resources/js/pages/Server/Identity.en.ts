// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Server/Identity.tsx` in English. */
export const serverIdentity = {
    title: 'Identity feed',
    line: 'Patient identity updates from the master patient index the CDR refused, each kept until you retry or settle it.',
    none: 'The CDR holds no refused identity message.',
    waiting: 'Waiting for review',
    received: 'Received',
    reason: 'Reason',
    attempts: 'Attempts',
    splits: 'Kept split',
    splitCount: (identifiers: number, subjects: number) =>
        `${identifiers === 1 ? '1 identifier' : `${String(identifiers)} identifiers`}, ${subjects === 1 ? '1 subject' : `${String(subjects)} subjects`}`,
    retry: 'Retry',
    settle: 'Settle…',
    settleTitle: 'Settle this message',
    settleLine: 'The message closes unapplied. No identity is chosen for it.',
    decision: 'Decision',
    discard: 'Discard, keep the splits',
    liftSplits: 'Lift the splits',
    why: 'Reason',
    whyError: 'Write why, in at most 1000 characters.',
    confirm: 'Settle',
    note: 'A merge never moves compositions between EHRs on its own; an administrator decides when both subjects have a record.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    serverIdentity: 'Identity feed',
};

/** What the shell says once after a write of this page. */
export const notices = {
    messageRetried: 'The CDR applies the message again.',
    messageSettled: 'The message is settled.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        serverIdentity: typeof serverIdentity;
    }
    interface PageNav {
        serverIdentity: string;
    }
}
