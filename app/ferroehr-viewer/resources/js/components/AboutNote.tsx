// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { StatusBadge } from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';
import { aboutText } from '@/lib/clinical';
import type { About } from '@/types/view';

/** Whom a row is about, beside its name, when that is not the patient; nothing for the patient. */
export function AboutNote({ about }: Readonly<{ about: About | null }>) {
    const { entry } = useViewerMessages().values;
    if (about === null) return null;
    return <StatusBadge tone="warn">{aboutText(about, entry)}</StatusBadge>;
}
