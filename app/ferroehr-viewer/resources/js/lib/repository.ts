// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { postForSteps } from '@/lib/steps';
import type { Part } from '@/types/view';

/** One EHR or party a dump or a load reports (`cdr::repository::Failed`). */
export type LeftOut = { kind: string; id: string; taken: boolean; error: string | null };

/** What the dialog of a dump asks; a load asks the location alone. */
export type DumpFields = { location: string; format: string; compression: string };

/** How far the CDR is; the EHRs there are, when it knows. */
export type Progress = { ehrs: number; ehrsTotal: number | null; parties: number };

/** One line of the viewer's answer (`cdr::repository::Step`); every line but a running one ends the work. */
type Step = ({ state: 'running' } & Progress) | Part<LeftOut[]>;

/**
 * Asks the CDR to dump the repository to, or load it from, its own file system, tells `onProgress`
 * how far it is and answers what it left out. An outcome nobody knows is a failure without a status.
 */
export async function moveRepository(
    way: 'dump' | 'load',
    fields: Readonly<Partial<DumpFields>>,
    onProgress: (progress: Progress) => void,
): Promise<Part<LeftOut[]>> {
    const last = await postForSteps<Step>(`/server/repository/${way}`, fields, (step) => {
        if (step.state !== 'running') return false;
        onProgress({ ehrs: step.ehrs, ehrsTotal: step.ehrsTotal, parties: step.parties });
        return true;
    });
    if (last.state === 'failed') return last;
    if (last.value === null || last.value.state === 'running') {
        return { state: 'failed', failure: { kind: 'unreachable', status: null } };
    }
    return last.value;
}
