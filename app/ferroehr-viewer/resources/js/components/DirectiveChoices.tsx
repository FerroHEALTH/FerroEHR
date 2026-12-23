// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Checkbox, Input } from '@ferrohealth/ui';
import { useState } from 'react';

import { useViewerMessages } from '@/lang';

/** One choice: its value, its words and what stands beside them. */
type Choice = { value: string; label: string; hint: string };

/**
 * A list to choose one or more of, with a filter over it. The chosen ones stay in view whatever the
 * filter holds, so nothing is chosen out of sight.
 */
export function DirectiveChoices({
    id,
    legend,
    choices,
    chosen,
    onChange,
    empty,
}: Readonly<{
    id: string;
    legend: string;
    choices: Choice[];
    chosen: string[];
    onChange: (chosen: string[]) => void;
    /** What stands where there is nothing to choose. */
    empty: string;
}>) {
    const t = useViewerMessages().directive;
    const [filter, setFilter] = useState('');
    const term = filter.trim().toLowerCase();
    const shown = choices.filter(
        ({ value, label, hint }) => chosen.includes(value) || `${label} ${hint} ${value}`.toLowerCase().includes(term),
    );
    if (choices.length === 0) return <p className="text-muted-foreground text-sm">{empty}</p>;
    return (
        <fieldset className="flex flex-col gap-2">
            <legend className="mb-2 text-sm font-medium">{legend}</legend>
            {choices.length > 8 ? (
                <Input
                    type="search"
                    autoComplete="off"
                    aria-label={t.filter}
                    placeholder={t.filter}
                    value={filter}
                    onChange={(event) => setFilter(event.target.value)}
                />
            ) : null}
            <ul className="flex max-h-56 flex-col overflow-y-auto rounded-md border px-3 py-1">
                {shown.map(({ value, label, hint }, index) => (
                    <li key={value} className="flex items-start gap-3 border-b py-2 last:border-b-0">
                        <Checkbox
                            id={`${id}-${index}`}
                            className="mt-0.5"
                            checked={chosen.includes(value)}
                            onCheckedChange={(checked) =>
                                onChange(checked === true ? [...chosen, value] : chosen.filter((one) => one !== value))
                            }
                        />
                        <label htmlFor={`${id}-${index}`} className="flex min-w-0 flex-col text-sm">
                            <span className="[overflow-wrap:anywhere]">{label}</span>
                            <span className="text-muted-foreground text-xs">{hint}</span>
                        </label>
                    </li>
                ))}
                {shown.length === 0 ? <li className="text-muted-foreground py-2 text-sm">{t.noMatch}</li> : null}
            </ul>
        </fieldset>
    );
}
