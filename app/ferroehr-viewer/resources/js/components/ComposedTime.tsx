// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { RecordedTime } from '@/components/RecordedTime';
import { useViewerMessages } from '@/lang';

/** When a document's context started, else when it was committed, said as such (RM 1.2.0 `COMPOSITION.context` is 0..1). */
export function ComposedTime({ start, committed }: Readonly<{ start: string | null; committed: string | null }>) {
    const t = useViewerMessages().composed;
    if (start) return <RecordedTime at={start} />;
    if (!committed) return null;
    return (
        <>
            {t.committed} <RecordedTime at={committed} />
        </>
    );
}
