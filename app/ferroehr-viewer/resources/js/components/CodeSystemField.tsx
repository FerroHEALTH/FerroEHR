// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Field,
    FieldLabel,
    Input,
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
} from '@ferrohealth/ui';
import { useState } from 'react';

import { useViewerMessages } from '@/lang';
import { CODE_SYSTEMS } from '@/lib/terminology';

/** What the list says for a code system it does not name. */
const OTHER = 'other';

/** The choice of a code system: one of the named ones, or the URL of another. */
export function CodeSystemField({ value, onChange }: Readonly<{ value: string; onChange: (system: string) => void }>) {
    const t = useViewerMessages().codeSystem;
    const named = CODE_SYSTEMS.some((system) => system.id === value);
    const [other, setOther] = useState(!named);
    const items = [
        ...CODE_SYSTEMS.map((system) => ({ value: system.id, label: system.name })),
        { value: OTHER, label: t.other },
    ];
    return (
        <div className="flex flex-wrap items-end gap-3">
            <Field className="w-full sm:w-56">
                <FieldLabel htmlFor="code-system">{t.label}</FieldLabel>
                <Select
                    items={items}
                    value={other ? OTHER : value}
                    onValueChange={(chosen) => {
                        setOther(chosen === OTHER);
                        onChange(chosen === OTHER ? '' : (chosen ?? ''));
                    }}
                >
                    <SelectTrigger id="code-system" className="w-full">
                        <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                        {items.map((item) => (
                            <SelectItem key={item.value} value={item.value}>
                                {item.label}
                            </SelectItem>
                        ))}
                    </SelectContent>
                </Select>
            </Field>
            {other ? (
                <Field className="min-w-0 flex-1 sm:min-w-72">
                    <FieldLabel htmlFor="code-system-url">{t.url}</FieldLabel>
                    <Input
                        id="code-system-url"
                        className="font-mono"
                        value={value}
                        onChange={(event) => onChange(event.target.value)}
                        required
                    />
                </Field>
            ) : null}
        </div>
    );
}
