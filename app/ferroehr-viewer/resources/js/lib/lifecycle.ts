// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { LifecycleStates, Part } from '@/types/view';

/** The code of a complete version (openEHR terminology, group "version lifecycle state"). */
export const COMPLETE = '532';

/** The code of a draft. */
export const INCOMPLETE = '553';

/** The state a new version of `version` starts with: the one it has, or empty where it cannot stay in it. */
export function keptState({ lifecycle, nextStates }: LifecycleStates): string {
    return lifecycle !== null && nextStates.includes(lifecycle) ? lifecycle : '';
}

/** The state a new version starts with, empty as well when the stored one was not read. */
export function keptStateOf(states: Part<LifecycleStates> | null): string {
    return states?.state === 'read' ? keptState(states.value) : '';
}
