// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { FormField, FormInput, TemplateForm } from '@/types/view';

/** Each input's text, by the FLAT key it writes. */
export type Values = Record<string, string>;

/** The magnitude and unit inputs of a quantity, when `field` is one. */
export function quantity(field: FormField): { magnitude: FormInput; unit: FormInput } | null {
    const magnitude = field.inputs.find((input) => input.suffix === 'magnitude');
    const unit = field.inputs.find((input) => input.suffix === 'units');
    return magnitude && unit && field.inputs.length === 2 ? { magnitude, unit } : null;
}

/** The input that says how to read a field's numbers and nothing alone: a unit, or a kind of proportion. */
function reading(field: FormField): FormInput | undefined {
    if (field.rmType === 'DV_PROPORTION') return field.inputs.find((input) => input.suffix === 'type');
    return quantity(field)?.unit;
}

/**
 * The values a form starts with: the unit of a quantity or the kind of a proportion that
 * allows one, so the numbers are written with it, and `filled` over them.
 */
export function startingValues(form: TemplateForm, filled: Values = {}): Values {
    const values: Values = {};
    for (const group of form.groups)
        for (const field of group.fields) {
            const input = reading(field);
            const only = input?.choices.length === 1 ? input.choices[0] : undefined;
            if (input && only) values[input.key] = only.value;
        }
    return { ...values, ...filled };
}

/** The care setting a new composition starts with: the one its template allows, or empty when a person picks it. */
export function startingSetting(form: TemplateForm): string {
    const [only = '', ...others] = form.settings;
    return others.length === 0 ? only : '';
}

/** Whether `field` holds no value: the unit or the kind the form chose for it is none. */
export function isEmpty(field: FormField, values: Values): boolean {
    const alone = reading(field)?.key;
    return field.inputs.every((input) => input.key === alone || (values[input.key] ?? '').trim() === '');
}

/**
 * The values a form posts: a field whose inputs hold nothing but the unit or the kind the form
 * chose for it writes nothing, so an empty quantity leaves no lone unit behind, and neither does a field whose
 * stored value the form cannot carry.
 */
export function postedValues(form: TemplateForm, values: Values): Values {
    const posted: Values = {};
    for (const group of form.groups)
        for (const field of group.fields) {
            if (field.locked || isEmpty(field, values)) continue;
            const inputs = field.status ? [...field.inputs, field.status] : field.inputs;
            for (const input of inputs) posted[input.key] = values[input.key] ?? '';
        }
    return posted;
}

/** What a date or time control of the browser can hold: no time zone and no partial date. */
const FITS: Partial<Record<string, RegExp>> = {
    date: /^\d{4}-\d\d-\d\d$/,
    time: /^\d\d:\d\d(:\d\d(\.\d{1,3})?)?$/,
    'datetime-local': /^\d{4}-\d\d-\d\dT\d\d:\d\d(:\d\d(\.\d{1,3})?)?$/,
};

/**
 * The type of the control for `kind`, a text one when `value` is a stored value the browser's date
 * or time control would show as empty.
 */
export function controlType(kind: string, value: string): string {
    const type = { DATE: 'date', TIME: 'time', DATETIME: 'datetime-local' }[kind] ?? 'text';
    return value === '' || (FITS[type]?.test(value) ?? true) ? type : 'text';
}

/** Whether a text `value` needs a control of several lines, since a single line drops its breaks. */
export function isMultiline(value: string): boolean {
    return value.includes('\n');
}

/**
 * What keeps the blank `field` from taking a value: another of `fields` has the value of its element,
 * as an element holds one kind of value. `locked` when that one cannot be cleared.
 */
export function takenBy(field: FormField, fields: FormField[], values: Values): 'held' | 'locked' | undefined {
    if (!isEmpty(field, values)) return undefined;
    const others = fields.filter((other) => field.otherKinds?.includes(other.key));
    if (others.some((other) => other.locked && other.locked.texts.length > 0)) return 'locked';
    return others.some((other) => !isEmpty(other, values)) ? 'held' : undefined;
}
