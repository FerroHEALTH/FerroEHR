// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { FormField, FormInput, TemplateForm } from '@/types/view';

/** The text of each input of a form, by its FLAT key. */
export type Values = Record<string, string>;

/** The magnitude and unit inputs of a quantity, when `field` is one. */
export function quantity(field: FormField): { magnitude: FormInput; unit: FormInput } | null {
    const magnitude = field.inputs.find((input) => input.suffix === 'magnitude');
    const unit = field.inputs.find((input) => input.suffix === 'unit');
    return magnitude && unit && field.inputs.length === 2 ? { magnitude, unit } : null;
}

/**
 * The values a form starts with: the one unit of a quantity that allows one, so a magnitude is
 * written with its unit, and `filled` over them.
 */
export function startingValues(form: TemplateForm, filled: Values = {}): Values {
    const values: Values = {};
    for (const group of form.groups)
        for (const field of group.fields) {
            const pair = quantity(field);
            const only = pair?.unit.choices.length === 1 ? pair.unit.choices[0] : undefined;
            if (pair && only) values[pair.unit.key] = only.value;
        }
    return { ...values, ...filled };
}

/**
 * The values a form posts: a field whose inputs hold nothing but the unit the form chose for it
 * writes nothing, so an empty quantity leaves no lone unit behind.
 */
export function postedValues(form: TemplateForm, values: Values): Values {
    const posted: Values = {};
    for (const group of form.groups)
        for (const field of group.fields) {
            const unit = quantity(field)?.unit.key;
            const filled = field.inputs.some((input) => input.key !== unit && (values[input.key] ?? '').trim() !== '');
            if (filled) for (const input of field.inputs) posted[input.key] = values[input.key] ?? '';
        }
    return posted;
}
