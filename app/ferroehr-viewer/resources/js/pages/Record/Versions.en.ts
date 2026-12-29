// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Record/Versions.tsx` in English. */
export const versions = {
    title: '{name}: versions',
    line: '{template} · versioned object {object} · {count}',
    count: { one: '{count} version', other: '{count} versions' },
    caption: 'The versions of this composition',
    version: 'Version',
    committed: 'Committed',
    committer: 'Committer',
    change: 'Change',
    signature: 'Signature',
    compare: 'Compare',
    signed: 'Signed',
    unsigned: 'Not signed',
    base: 'Base',
    shown: 'Shown',
    between: 'v{from} to v{to}',
    changes: 'Changes from v{from} to v{to}',
    tally: '{added} added, {removed} removed',
    first: 'This version is the base: it has no version before it.',
    envelope: 'Version {number} envelope',
    received: 'Received from',
    committedThere: 'Committed there',
    committerThere: 'Committer there',
    lifecycle: 'Lifecycle state',
    attestations: 'Attestations',
    description: 'Change description',
    openLatest: 'Open latest',
    back: 'Back to the composition',
    noChange: 'The two versions record the same values.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    versions: 'Versions',
};

declare module '@/lang/compose' {
    interface PageMessages {
        versions: typeof versions;
    }
    interface PageNav {
        versions: string;
    }
}
