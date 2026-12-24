// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { useViewerMessages } from '@/lang';
import type { CommittedBy } from '@/types/view';

/** Who committed: a version's audit tells the person from a representative, a contribution's row does not. */
type Committer = { committer: string | null; by: CommittedBy | 'personOrRepresentative' };

/**
 * Who committed a version, in words. RM common names the record's own person by `PARTY_SELF`, which
 * holds no name, and the CDR stores a representative without one. The CDR names itself where it
 * commits, so a committer without a name is never the system.
 */
export function useCommitter(): (commit: Committer) => string {
    const t = useViewerMessages().committer;
    return ({ committer, by }) => committer ?? t[by];
}
