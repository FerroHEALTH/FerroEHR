// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Field,
    FieldDescription,
    FieldError,
    FieldLabel,
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
} from '@ferrohealth/ui';

/** A labelled select over `codes`, each written with its word of `words`. */
export function CodeSelect({
    id,
    label,
    description,
    codes,
    words,
    value,
    error,
    onChange,
}: Readonly<{
    id: string;
    label: string;
    description?: string;
    codes: string[];
    words: Record<string, string>;
    value: string;
    error?: string | undefined;
    onChange: (code: string) => void;
}>) {
    const items = codes.map((code) => ({ value: code, label: words[code] ?? code }));
    return (
        <Field data-invalid={error ? true : undefined}>
            <FieldLabel htmlFor={id}>{label}</FieldLabel>
            <Select
                items={items}
                value={value}
                onValueChange={(next: string | null) => next !== null && onChange(next)}
            >
                <SelectTrigger id={id} className="w-full">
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
            {description ? <FieldDescription>{description}</FieldDescription> : null}
            {error ? <FieldError>{error}</FieldError> : null}
        </Field>
    );
}
