// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Record/Contributions.tsx` in English. */
export const contributions = {
    tab: 'Contributions',
    title: 'Contributions',
    perDay: 'Contributions per day',
    lastDays: { one: 'Last 30 days: {count} contribution', other: 'Last 30 days: {count} contributions' },
    series: 'Contributions',
    since: 'The newest {count}, since {day}. Older ones in these 30 days are not drawn.',
    summary: '{count} contributions in the last {days} days, by the day they were committed.',
    caption: 'The contributions of the last 30 days, newest first',
    commitSeveral: 'Commit several changes',
    filter: 'Filter contributions…',
    changeColumn: 'Change',
    contribution: 'Contribution',
    committed: 'Committed',
    committer: 'Committer',
    change: 'Change type',
    versions: 'Versions',
    count: 'Count',
    clear: 'Clear filters',
    none: 'No contribution in the last 30 days.',
    unread: 'The CDR did not answer this contribution.',
    composition: 'A composition',
    capped: 'The newest {count} contributions of the last 30 days are listed.',
    kinds: { ehrStatus: 'EHR status', ehrAccess: 'Access settings', directory: 'Directory' },
    changes: {
        creation: 'Creation',
        amendment: 'Amendment',
        modification: 'Modification',
        synthesis: 'Synthesis',
        deleted: 'Deleted',
        attestation: 'Attestation',
        unknown: 'Unknown',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    contributions: 'Contributions',
};

declare module '@/lang/compose' {
    interface PageMessages {
        contributions: typeof contributions;
    }
    interface PageNav {
        contributions: string;
    }
}
