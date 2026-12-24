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

/** The units of an ISO 8601 duration, in the order it writes them, by their `Intl` unit names. */
const PERIOD_UNITS = [
    ['Y', 'year'],
    ['M', 'month'],
    ['W', 'week'],
    ['D', 'day'],
    ['H', 'hour'],
    ['TM', 'minute'],
    ['S', 'second'],
] as const;

/**
 * An ISO 8601 duration such as `P1Y6M` or `PT15M` written in `locale` (`1 year and 6 months`), or
 * the duration as given when it is not of that form.
 */
export function period(locale: string, iso: string): string {
    const match = /^P(?:(\d+)Y)?(?:(\d+)M)?(?:(\d+)W)?(?:(\d+)D)?(?:T(?:(\d+)H)?(?:(\d+)M)?(?:(\d+)S)?)?$/.exec(iso);
    if (match === null || iso === 'P' || iso.endsWith('T')) return iso;
    const parts = PERIOD_UNITS.flatMap(([, unit], index) => {
        const amount = match[index + 1];
        return amount === undefined
            ? []
            : [new Intl.NumberFormat(locale, { style: 'unit', unit, unitDisplay: 'long' }).format(Number(amount))];
    });
    return new Intl.ListFormat(locale, { style: 'long', type: 'conjunction' }).format(parts);
}
