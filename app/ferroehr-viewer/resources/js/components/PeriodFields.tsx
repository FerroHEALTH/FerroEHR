// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Field, FieldDescription, FieldError, FieldLabel, Input } from '@ferrohealth/ui';

/** One day of the period: its label, its value, and what to know or correct of it. */
type Day = { label: string; value: string; line?: string; error?: string };

/** The first and the last day of a relationship, each a calendar day or empty. */
export function PeriodFields({
    id,
    from,
    until,
    onChange,
}: Readonly<{
    /** What the ids of the two fields open with. */
    id: string;
    from: Day;
    until: Day;
    onChange: (days: { from: string } | { until: string }) => void;
}>) {
    const field = (name: string, day: Day, change: (value: string) => void) => (
        <Field data-invalid={day.error ? true : undefined}>
            <FieldLabel htmlFor={`${id}-${name}`}>{day.label}</FieldLabel>
            <Input
                id={`${id}-${name}`}
                type="date"
                value={day.value}
                onChange={(event) => change(event.target.value)}
                aria-invalid={day.error ? true : undefined}
            />
            {day.line ? <FieldDescription>{day.line}</FieldDescription> : null}
            {day.error ? <FieldError>{day.error}</FieldError> : null}
        </Field>
    );
    return (
        <div className="grid gap-4 sm:grid-cols-2">
            {field('from', from, (value) => onChange({ from: value }))}
            {field('until', until, (value) => onChange({ until: value }))}
        </div>
    );
}
