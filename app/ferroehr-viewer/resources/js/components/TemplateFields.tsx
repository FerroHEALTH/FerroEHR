// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    Field,
    FieldDescription,
    FieldError,
    FieldLabel,
    Input,
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
    useFormat,
} from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import type { Bounds, FormField, FormInput, TemplateForm } from '@/types/view';

/** Each input's text, by the FLAT key it writes. */
export type Values = Record<string, string>;

/** The value a select holds for "none", which a Select item cannot carry as an empty string. */
const NONE = '\u0000';

/** The magnitude and unit inputs of a quantity, when `field` is one. */
function quantity(field: FormField): { magnitude: FormInput; unit: FormInput } | null {
    const magnitude = field.inputs.find((input) => input.suffix === 'magnitude');
    const unit = field.inputs.find((input) => input.suffix === 'units');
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

/** The bounds `bounds` in words, or nothing when both ends are open. */
function useBoundsLine(bounds: Bounds | undefined): string | undefined {
    const t = useViewerMessages().composeForm;
    const { number } = useFormat();
    if (!bounds) return undefined;
    if (bounds.min !== null && bounds.max !== null)
        return fill(t.between, { min: number(bounds.min), max: number(bounds.max) });
    if (bounds.min !== null) return fill(t.atLeast, { min: number(bounds.min) });
    if (bounds.max !== null) return fill(t.atMost, { max: number(bounds.max) });
    return undefined;
}

/** A select over `choices`, with "none" first so a value can be taken back. */
function ChoiceSelect({
    id,
    label,
    value,
    choices,
    invalid,
    onChange,
}: Readonly<{
    id: string;
    /** The name of a select no label of its own names. */
    label?: string;
    value: string;
    choices: { value: string; label: string }[];
    invalid: boolean;
    onChange: (value: string) => void;
}>) {
    const t = useViewerMessages().composeForm;
    const items = [{ value: NONE, label: t.none }, ...choices];
    return (
        <Select
            items={items}
            value={value || NONE}
            onValueChange={(next: string | null) => next !== null && onChange(next === NONE ? '' : next)}
        >
            <SelectTrigger id={id} aria-label={label} className="w-full" aria-invalid={invalid ? true : undefined}>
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
    );
}

/** The control of one input: a select over its list, else an input of its kind. */
function Control({
    id,
    input,
    value,
    invalid,
    onChange,
}: Readonly<{ id: string; input: FormInput; value: string; invalid: boolean; onChange: (value: string) => void }>) {
    const t = useViewerMessages().composeForm;
    if (input.choices.length > 0)
        return <ChoiceSelect id={id} value={value} choices={input.choices} invalid={invalid} onChange={onChange} />;
    if (input.kind === 'BOOLEAN')
        return (
            <ChoiceSelect
                id={id}
                value={value}
                choices={[
                    { value: 'true', label: t.yes },
                    { value: 'false', label: t.no },
                ]}
                invalid={invalid}
                onChange={onChange}
            />
        );
    const numeric = ['INTEGER', 'DECIMAL', 'COUNT', 'QUANTITY'].includes(input.kind);
    const type = { DATE: 'date', TIME: 'time', DATETIME: 'datetime-local' }[input.kind as string] ?? 'text';
    return (
        <Input
            id={id}
            type={type}
            inputMode={numeric ? (input.kind === 'DECIMAL' ? 'decimal' : 'numeric') : undefined}
            autoComplete="off"
            aria-invalid={invalid ? true : undefined}
            value={value}
            onChange={(event) => onChange(event.target.value)}
        />
    );
}

/** One field: a quantity as its magnitude beside its unit, any other field as one control per input. */
function TemplateField({
    id,
    field,
    values,
    errors,
    onChange,
}: Readonly<{
    id: string;
    field: FormField;
    values: Values;
    errors: Partial<Record<string, string>>;
    onChange: (key: string, value: string) => void;
}>) {
    const t = useViewerMessages().composeForm;
    const pair = quantity(field);
    const unitValue = pair ? (values[pair.unit.key] ?? '') : '';
    const chosenUnit = pair?.unit.choices.find((choice) => choice.value === unitValue);
    const boundsLine = useBoundsLine(pair ? (chosenUnit?.bounds ?? pair.magnitude.bounds) : field.inputs[0]?.bounds);
    const errorOf = (input: FormInput) => {
        const code = errors[`values.${input.key}`];
        return code ? (t.valueErrors[code] ?? code) : undefined;
    };
    const label = (
        <>
            {field.label}
            {field.required ? <span className="text-muted-foreground font-normal"> {t.required}</span> : null}
        </>
    );
    if (pair) {
        const error = errorOf(pair.magnitude) ?? errorOf(pair.unit);
        return (
            <Field data-invalid={error ? true : undefined}>
                <FieldLabel htmlFor={id}>{label}</FieldLabel>
                <div className="grid grid-cols-[1fr_7.5rem] items-center gap-2">
                    <Control
                        id={id}
                        input={pair.magnitude}
                        value={values[pair.magnitude.key] ?? ''}
                        invalid={Boolean(error)}
                        onChange={(value) => onChange(pair.magnitude.key, value)}
                    />
                    {pair.unit.choices.length === 1 ? (
                        <span className="text-muted-foreground text-sm">{pair.unit.choices[0]?.label}</span>
                    ) : (
                        <ChoiceSelect
                            id={`${id}-unit`}
                            label={fill(t.unitOf, { field: field.label })}
                            value={unitValue}
                            choices={pair.unit.choices}
                            invalid={false}
                            onChange={(value) => onChange(pair.unit.key, value)}
                        />
                    )}
                </div>
                {boundsLine ? <FieldDescription>{boundsLine}</FieldDescription> : null}
                {error ? <FieldError>{error}</FieldError> : null}
            </Field>
        );
    }
    return (
        <>
            {field.inputs.map((input, index) => {
                const error = errorOf(input);
                const inputId = index === 0 ? id : `${id}-${index}`;
                return (
                    <Field key={input.key} data-invalid={error ? true : undefined}>
                        <FieldLabel htmlFor={inputId}>
                            {label}
                            {field.inputs.length > 1 && input.suffix ? (
                                <span className="text-muted-foreground font-normal"> ({input.suffix})</span>
                            ) : null}
                        </FieldLabel>
                        <Control
                            id={inputId}
                            input={input}
                            value={values[input.key] ?? ''}
                            invalid={Boolean(error)}
                            onChange={(value) => onChange(input.key, value)}
                        />
                        {index === 0 && boundsLine ? <FieldDescription>{boundsLine}</FieldDescription> : null}
                        {error ? <FieldError>{error}</FieldError> : null}
                    </Field>
                );
            })}
        </>
    );
}

/** The fields of a template's form, one card per item of the composition, its archetype beside its name. */
export function TemplateFields({
    form,
    values,
    errors,
    onChange,
}: Readonly<{
    form: TemplateForm;
    values: Values;
    errors: Partial<Record<string, string>>;
    onChange: (key: string, value: string) => void;
}>) {
    return (
        <>
            {form.groups.map((group, groupIndex) => (
                <Card key={`${group.name}-${groupIndex}`}>
                    <CardHeader className="flex flex-row flex-wrap items-baseline gap-2">
                        <CardTitle className="mr-auto">{group.name}</CardTitle>
                        {group.archetype ? (
                            <span className="text-muted-foreground font-mono text-xs">{group.archetype}</span>
                        ) : null}
                    </CardHeader>
                    <CardContent className="grid grid-cols-[repeat(auto-fit,minmax(13.75rem,1fr))] gap-4">
                        {group.fields.map((field, fieldIndex) => (
                            <TemplateField
                                key={field.key}
                                id={`field-${groupIndex}-${fieldIndex}`}
                                field={field}
                                values={values}
                                errors={errors}
                                onChange={onChange}
                            />
                        ))}
                    </CardContent>
                </Card>
            ))}
        </>
    );
}
