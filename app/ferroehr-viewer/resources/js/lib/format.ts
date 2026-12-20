// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { plural, type PluralForms } from '@ferrohealth/ui';

/** `template` with each `{name}` replaced by its value in `values`; an unknown name stays as written. */
export function fill(template: string, values: Readonly<Record<string, string | number>>): string {
    return template.replace(/\{(\w+)\}/g, (whole, name: string) => {
        const value = values[name];
        return value === undefined ? whole : String(value);
    });
}

/** The form of `forms` the count `n` takes in `locale`, with `{count}` written as `written`. */
export function counted(locale: string, n: number, forms: PluralForms, written: string): string {
    return fill(plural(locale, n, forms), { count: written });
}

/** The initials a header's avatar draws for `name`: the first letters of its first and last words, or undefined without a name. */
export function initials(name: string | null): string | undefined {
    const words = (name ?? '').trim().split(/\s+/).filter(Boolean);
    const first = words[0];
    if (first === undefined) return undefined;
    const last = words.length > 1 ? words[words.length - 1] : undefined;
    return [first, last]
        .filter((word): word is string => word !== undefined)
        .map((word) => (Array.from(word)[0] ?? '').toLocaleUpperCase())
        .join('');
}
