// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { FailureNote } from '@/components/FailureNote';
import { LifecycleSelect } from '@/components/LifecycleSelect';
import { COMPLETE } from '@/lib/lifecycle';
import type { LifecycleStates, Part } from '@/types/view';

/**
 * The state a new version is saved in, for a form over a version that is not complete. A complete one
 * stays complete without a word, so its form shows no field.
 */
export function StateField({
    states,
    value,
    error,
    onChange,
}: Readonly<{
    states: Part<LifecycleStates> | null;
    value: string;
    error?: string | undefined;
    onChange: (code: string) => void;
}>) {
    if (states === null) return null;
    if (states.state === 'failed') return <FailureNote failure={states.failure} />;
    if (states.value.lifecycle === COMPLETE || states.value.nextStates.length === 0) return null;
    return <LifecycleSelect version={states.value} value={value} error={error} onChange={onChange} />;
}
