// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { CodeSelect } from '@/components/CodeSelect';
import { useViewerMessages } from '@/lang';
import { keptState } from '@/lib/lifecycle';
import { fill } from '@/lib/format';
import type { LifecycleStates } from '@/types/view';

/**
 * The lifecycle state a new version of `version` is saved in. Its line names the state the version has,
 * and says so when the new one cannot keep it (RM common, "Version Lifecycle").
 */
export function LifecycleSelect({
    version,
    value,
    error,
    onChange,
}: Readonly<{
    version: LifecycleStates;
    value: string;
    error?: string | undefined;
    onChange: (code: string) => void;
}>) {
    const t = useViewerMessages().compositionEdit;
    const state = t.lifecycles[version.lifecycle ?? ''] ?? t.lifecycleUnknown;
    return (
        <CodeSelect
            id="lifecycle"
            label={t.lifecycle}
            description={fill(keptState(version) === '' ? t.lifecycleAsked : t.lifecycleKept, { state })}
            placeholder={t.pickLifecycle}
            codes={version.nextStates}
            words={t.lifecycles}
            value={value}
            error={error ? t.errors.lifecycle : undefined}
            onChange={onChange}
        />
    );
}
