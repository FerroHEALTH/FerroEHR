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
