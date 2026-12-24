// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Field, FieldError, FieldLabel, Input } from '@ferrohealth/ui';

import { CodeSelect } from '@/components/CodeSelect';
import { useViewerMessages } from '@/lang';

/** The care event a new composition records: its start, a `datetime-local` value, and its setting. */
export type CareEvent = { start: string; setting: string };

/** The start and the setting of a new composition's care event. */
export function EventFields({
    event,
    settings,
    errors,
    onChange,
}: Readonly<{
    event: CareEvent;
    settings: string[];
    errors: Partial<Record<string, string>>;
    onChange: (change: Partial<CareEvent>) => void;
}>) {
    const t = useViewerMessages().newComposition;
    return (
        <>
            <Field data-invalid={errors.start ? true : undefined}>
                <FieldLabel htmlFor="start">{t.start}</FieldLabel>
                <Input
                    id="start"
                    type="datetime-local"
                    aria-invalid={errors.start ? true : undefined}
                    value={event.start}
                    onChange={(changed) => onChange({ start: changed.target.value })}
                />
                {errors.start ? <FieldError>{t.errors.start}</FieldError> : null}
            </Field>
            <CodeSelect
                id="setting"
                label={t.setting}
                placeholder={t.pickSetting}
                codes={settings}
                words={t.settings}
                value={event.setting}
                error={errors.setting ? t.errors.setting : undefined}
                onChange={(setting) => onChange({ setting })}
            />
        </>
    );
}
