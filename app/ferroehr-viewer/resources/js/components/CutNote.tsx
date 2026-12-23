// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { useFormat } from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';

/** That a list of a record shows its first `count` entries and the record holds more; nothing for a whole list. */
export function CutNote({ cut, count }: Readonly<{ cut: boolean; count: number }>) {
    const t = useViewerMessages().record;
    const { number } = useFormat();
    return cut ? (
        <p role="note" className="text-sm font-medium">
            {fill(t.cut, { count: number(count) })}
        </p>
    ) : null;
}
