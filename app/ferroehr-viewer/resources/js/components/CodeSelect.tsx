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

/** A labelled select over `codes`, each written with its word of `words`; an empty `value` shows the `placeholder`. */
export function CodeSelect({
    id,
    label,
    description,
    placeholder,
    codes,
    words,
    value,
    error,
    onChange,
}: Readonly<{
    id: string;
    label: string;
    description?: string;
    placeholder?: string;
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
                value={value === '' ? null : value}
                onValueChange={(next: string | null) => next !== null && onChange(next)}
            >
                <SelectTrigger
                    id={id}
                    aria-invalid={error ? true : undefined}
                    // NOTE: FerroHEALTH/FerroUI#1060, WCAG 2.2 SC 1.4.3: the kit's dark hover takes the
                    // placeholder under 4.5:1, so the background stays as it is at rest.
                    className="w-full dark:hover:bg-input/30"
                >
                    <SelectValue placeholder={placeholder} />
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
