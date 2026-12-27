// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { StatusBadge } from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';
import type { Draft } from '@/types/view';

/** That a row is out of a version its author has not finished (RM 1.2.0 common, "Version Lifecycle"); nothing for a finished one. */
export function DraftNote({ draft }: Readonly<{ draft: Draft | null }>) {
    const { drafts } = useViewerMessages().record;
    return draft === null ? null : <StatusBadge tone="warn">{drafts[draft]}</StatusBadge>;
}
