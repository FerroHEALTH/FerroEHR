// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { EditedVersion } from '@/types/view';

/** The state a new version of `version` starts with: the one it has, or empty where it cannot stay in it. */
export function keptState({ lifecycle, nextStates }: Pick<EditedVersion, 'lifecycle' | 'nextStates'>): string {
    return lifecycle !== null && nextStates.includes(lifecycle) ? lifecycle : '';
}
