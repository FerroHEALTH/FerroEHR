// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

// The cards of a form: which entry stands under which section, which one starts open and where a
// refused value is. No specification governs how a form is drawn: our own design.

import { isEmpty, quantity, type Values } from './form';
import type { FormField, FormGroup, FormInput, FormSection, TemplateForm } from '@/types/view';

/** What a form draws at one place: an entry, or a section with what stands in it. */
export type Block = { group: FormGroup } | { section: FormSection; blocks: Block[] };

/** `groups` under the sections around them, those of the first `depth` levels left out. */
export function blocksOf(groups: readonly FormGroup[], depth = 0): Block[] {
    const blocks: Block[] = [];
    let at = 0;
    while (at < groups.length) {
        const group = groups[at] as FormGroup;
        const section = group.sections[depth];
        if (!section) {
            blocks.push({ group });
            at += 1;
            continue;
        }
        const end = groups.findIndex((other, index) => index > at && other.sections[depth]?.key !== section.key);
        const within = groups.slice(at, end === -1 ? undefined : end);
        blocks.push({ section, blocks: blocksOf(within, depth + 1) });
        at += within.length;
    }
    return blocks;
}

/** Whether `group` holds a value: one a person typed, or a stored one the form shows, locks or counts. */
export function holds(group: FormGroup, values: Values): boolean {
    return (
        (group.more ?? 0) > 0 ||
        group.fields.some((field) => (field.locked?.texts.length ?? 0) > 0 || !isEmpty(field, values))
    );
}

/**
 * The keys of the groups of `form` that start open: those that hold a value and those the template asks
 * for, in a section it asks for or that holds a value.
 */
export function startsOpen(form: TemplateForm, values: Values): string[] {
    const held = form.groups.filter((group) => holds(group, values));
    const isThere = (section: FormSection) =>
        section.required || held.some((group) => group.sections.some((around) => around.key === section.key));
    return form.groups
        .filter((group) => held.includes(group) || (group.required && group.sections.every(isThere)))
        .map((group) => group.key);
}

/** The id of the control of the input at `input` of the field at `field` of the group at `group`. */
export function controlId(group: number, field: number, input = 0): string {
    return input === 0 ? `field-${group}-${field}` : `field-${group}-${field}-${input}`;
}

/** The id of the control of a quantity's unit, beside that of its number at `control`. */
export function unitId(control: string): string {
    return `${control}-unit`;
}

/** The id of the button that folds the group at `group`. */
export function foldId(group: number): string {
    return `entry-${group}`;
}

/** A value of the form that a save refused. */
export type RefusedValue = {
    group: FormGroup;
    field: FormField;
    /** The suffix of the input it is of, when its field has several. */
    suffix: string | null;
    /** The code of the refusal. */
    code: string;
    /** The id of its control, and of the button of its card. */
    control: string;
    fold: string;
};

/** The values `errors` refuse, in the order of `form`. */
export function refusedValues(form: TemplateForm, errors: Partial<Record<string, string>>): RefusedValue[] {
    return form.groups.flatMap((group, groupAt) =>
        group.fields.flatMap((field, fieldAt) => {
            const pair = quantity(field);
            const controlOf = (input: FormInput, at: number) => {
                if (!pair) return controlId(groupAt, fieldAt, at);
                const number = controlId(groupAt, fieldAt);
                // The one unit a template allows is a text beside the number.
                const isPicked = input.choices.length > 1 || field.unlisted?.key === input.key;
                return input === pair.unit && isPicked ? unitId(number) : number;
            };
            return field.inputs.flatMap((input, inputAt): RefusedValue[] => {
                // A refusal of the field as a whole stands at its first input.
                const whole = inputAt === 0 ? errors[`values.${field.key}`] : undefined;
                const code = errors[`values.${input.key}`] ?? whole;
                if (!code) return [];
                return [
                    {
                        group,
                        field,
                        suffix: pair || field.inputs.length === 1 ? null : input.suffix,
                        code,
                        control: controlOf(input, inputAt),
                        fold: foldId(groupAt),
                    },
                ];
            });
        }),
    );
}
