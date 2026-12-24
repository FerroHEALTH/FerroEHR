// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { useRecorded } from '@/lib/use-recorded';

/** A recorded date or time as the page writes it; pointing at it gives the text as it is stored. */
export function RecordedTime({ at }: Readonly<{ at: string }>) {
    const { written } = useRecorded();
    return <span title={at}>{written(at)}</span>;
}
