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
    Textarea,
    useFormat,
    useLocale,
} from '@ferrohealth/ui';
import { type ReactNode, useState } from 'react';

import { useViewerMessages } from '@/lang';
import { decimalMark } from '@/lib/contribution';
import {
    controlType,
    isEmpty,
    isMultiline,
    quantity,
    takenBy,
    takenDecimals,
    typedDecimals,
    type Values,
} from '@/lib/form';
import { counted, fill } from '@/lib/format';
import { magnitudeWriter } from '@/lib/magnitude';
import type { Bounds, FormField, FormInput, TemplateForm } from '@/types/view';

/** The value a select holds for "none", which a Select item cannot carry as an empty string. */
const NONE = '\u0000';

/** The bounds `bounds` in words, or nothing when both ends are open. */
function useBoundsLine(bounds: Bounds | undefined): string | undefined {
    const t = useViewerMessages().composeForm;
    const write = magnitudeWriter(useLocale());
    const number = (bound: number) => write(bound, null);
    if (!bounds) return undefined;
    if (bounds.min !== null && bounds.max !== null)
        return fill(t.between, { min: number(bounds.min), max: number(bounds.max) });
    if (bounds.min !== null) return fill(t.atLeast, { min: number(bounds.min) });
    if (bounds.max !== null) return fill(t.atMost, { max: number(bounds.max) });
    return undefined;
}

/** What the template asks of the decimals, once a number is typed with fewer. */
function DecimalsLine({ field, values }: Readonly<{ field: FormField; values: Values }>) {
    const t = useViewerMessages().composeForm;
    const locale = useLocale();
    const { number } = useFormat();
    const least = takenDecimals(field, values)?.min ?? 0;
    const typed = typedDecimals(field, values, decimalMark(locale));
    if (typed === null || typed >= least) return null;
    return <FieldDescription role="status">{counted(locale, least, t.fewerDecimals, number(least))}</FieldDescription>;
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

/** The choices of `input`, the stored value its template does not allow among them, so a person can go back to it. */
function choicesOf(input: FormInput, unlisted: FormField['unlisted']): FormInput['choices'] {
    return unlisted?.key === input.key && input.choices.length > 0 ? [unlisted, ...input.choices] : input.choices;
}

/** That the template does not allow the stored value, for as long as the field holds it. */
function UnlistedLine({ field, values }: Readonly<{ field: FormField; values: Values }>) {
    const t = useViewerMessages().composeForm;
    const unlisted = field.unlisted;
    if (!unlisted || values[unlisted.key] !== unlisted.value) return null;
    return <FieldDescription role="status">{fill(t.unlisted, { value: unlisted.label })}</FieldDescription>;
}

/** The control of one input: a select over its list, else an input of its kind. */
function Control({
    id,
    input,
    unlisted,
    value,
    invalid,
    onChange,
}: Readonly<{
    id: string;
    input: FormInput;
    /** The stored value of the field its template does not allow. */
    unlisted?: FormField['unlisted'];
    value: string;
    invalid: boolean;
    onChange: (value: string) => void;
}>) {
    const t = useViewerMessages().composeForm;
    // Kept for as long as the field is drawn, so it does not change under the person's typing.
    const [type] = useState(() => controlType(input.kind, value));
    const [multiline] = useState(() => isMultiline(value));
    // The kinds of a proportion are the reference model's, so they come named and not worded.
    const choices = choicesOf(input, unlisted).map((choice) => ({
        ...choice,
        label: (input.suffix === 'type' ? t.kinds[choice.label] : undefined) ?? choice.label,
    }));
    if (input.choices.length > 0)
        return <ChoiceSelect id={id} value={value} choices={choices} invalid={invalid} onChange={onChange} />;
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
    if (multiline)
        return (
            <Textarea
                id={id}
                rows={4}
                aria-invalid={invalid ? true : undefined}
                value={value}
                onChange={(event) => onChange(event.target.value)}
            />
        );
    return (
        <Input
            id={id}
            type={type}
            inputMode={numeric ? (['DECIMAL', 'QUANTITY'].includes(input.kind) ? 'decimal' : 'numeric') : undefined}
            autoComplete="off"
            aria-invalid={invalid ? true : undefined}
            value={value}
            onChange={(event) => onChange(event.target.value)}
        />
    );
}

/** Which kind of value of its element a field is for, and which bound of an interval, where it is one. */
function KindOfValue({ field }: Readonly<{ field: FormField }>) {
    const t = useViewerMessages().composeForm;
    const bound = field.key.endsWith('/lower') ? t.from : field.key.endsWith('/upper') ? t.to : undefined;
    const kind = field.otherKinds?.length ? (t.valueKinds[field.rmType] ?? field.rmType) : undefined;
    const words = [bound, kind].filter((word) => word !== undefined).join(', ');
    return words ? <span className="text-muted-foreground font-normal"> ({words})</span> : null;
}

/** The stored `magnitude_status` beside a value, as a select: `<` 5 is another result than 5. */
function StatusSelect({
    id,
    field,
    status,
    value,
    onChange,
}: Readonly<{
    id: string;
    field: FormField;
    status: FormInput;
    value: string;
    onChange: (value: string) => void;
}>) {
    const t = useViewerMessages().composeForm;
    return (
        <ChoiceSelect
            id={`${id}-status`}
            label={fill(t.statusOf, { field: field.label })}
            value={value}
            choices={status.choices.map((choice) => ({ ...choice, label: t.statuses[choice.value] ?? choice.label }))}
            invalid={false}
            onChange={onChange}
        />
    );
}

/** What a change of the stored value takes with it, and, once it is cleared, what goes and stays. */
function GoesLine({
    field,
    values,
    draft,
    replaced,
}: Readonly<{
    field: FormField;
    values: Values;
    draft: boolean;
    /** Whether the element has a value of another kind now. */
    replaced: boolean;
}>) {
    const t = useViewerMessages().composeForm;
    const named = (attributes: string[]) => attributes.map((name) => t.attributes[name] ?? name).join(', ');
    const clearing = field.clearing;
    const emptied = isEmpty(field, values) && !replaced;
    // A draft may lack what the template asks, and never an attribute of its object.
    if (field.mandatory && emptied && !(draft && clearing))
        return <FieldDescription role="status">{t.mandatory}</FieldDescription>;
    if (clearing && emptied)
        return (
            <FieldDescription role="status">
                {[
                    fill(t.cleared, { entry: clearing.stays }),
                    ...(clearing.parts.length > 0 ? [fill(t.clearedParts, { parts: named(clearing.parts) })] : []),
                    ...clearing.clusters.map((cluster) =>
                        fill(field.required && !draft ? t.clearedRequired : t.clearedCluster, { cluster }),
                    ),
                ].join(' ')}
            </FieldDescription>
        );
    if (!field.goes?.length) return null;
    return <FieldDescription>{fill(t.goes, { parts: named(field.goes) })}</FieldDescription>;
}

/** A field the form does not write: its stored value, when it has one, and why there is no control. */
function LockedField({ label, locked }: Readonly<{ label: ReactNode; locked: NonNullable<FormField['locked']> }>) {
    const t = useViewerMessages().composeForm;
    return (
        <Field>
            <span className="text-sm font-medium">{label}</span>
            {locked.texts.length > 0 ? <p className="text-sm break-words">{locked.texts.join(' ')}</p> : null}
            <FieldDescription>
                {t.locks[locked.reason]}
                {locked.texts.length > 0 ? ` ${t.stays}` : null}
            </FieldDescription>
        </Field>
    );
}

/** One field: a quantity as its magnitude beside its unit, any other field as one control per input. */
function TemplateField({
    id,
    field,
    beside,
    values,
    errors,
    draft,
    onChange,
}: Readonly<{
    id: string;
    field: FormField;
    /** The fields of its item, among them the other kinds of value its element may take. */
    beside: FormField[];
    values: Values;
    errors: Partial<Record<string, string>>;
    draft: boolean;
    onChange: (key: string, value: string) => void;
}>) {
    const t = useViewerMessages().composeForm;
    const pair = quantity(field);
    const units = pair ? choicesOf(pair.unit, field.unlisted) : [];
    const unitValue = pair ? (values[pair.unit.key] ?? '') : '';
    const chosenUnit = pair?.unit.choices.find((choice) => choice.value === unitValue);
    const boundsLine = useBoundsLine(pair ? (chosenUnit?.bounds ?? pair.magnitude.bounds) : field.inputs[0]?.bounds);
    const locale = useLocale();
    const { number } = useFormat();
    const most = takenDecimals(field, values)?.max ?? 0;
    const errorOf = (input: FormInput) => {
        const code = errors[`values.${input.key}`];
        if (code === 'precision')
            return most === 0 ? t.wholeNumber : counted(locale, most, t.moreDecimals, number(most));
        return code ? (t.valueErrors[code] ?? code) : undefined;
    };
    // One run of text inside the label, whose parts would else wrap as blocks beside each other.
    const label = (
        <>
            {field.label}
            <KindOfValue field={field} />
            {field.required ? <span className="text-muted-foreground font-normal"> {t.required}</span> : null}
        </>
    );
    if (field.locked) return <LockedField label={label} locked={field.locked} />;
    const taken = takenBy(field, beside, values);
    // A cleared field whose element has another kind of value now says what the old one took along.
    if (taken && !field.clearing)
        return (
            <Field>
                <span className="text-sm font-medium">{label}</span>
                <FieldDescription>{t.taken[taken]}</FieldDescription>
            </Field>
        );
    const replaced = taken !== undefined;
    const status = field.status;
    const statusSelect = status ? (
        <StatusSelect
            id={id}
            field={field}
            status={status}
            value={values[status.key] ?? ''}
            onChange={(value) => onChange(status.key, value)}
        />
    ) : null;
    if (pair) {
        const error = errorOf(pair.magnitude) ?? errorOf(pair.unit);
        return (
            <Field data-invalid={error ? true : undefined}>
                <FieldLabel htmlFor={id}>
                    <span>{label}</span>
                </FieldLabel>
                {statusSelect}
                <div className="grid grid-cols-[1fr_7.5rem] items-center gap-2">
                    <Control
                        id={id}
                        input={pair.magnitude}
                        value={values[pair.magnitude.key] ?? ''}
                        invalid={Boolean(error)}
                        onChange={(value) => onChange(pair.magnitude.key, value)}
                    />
                    {units.length === 1 ? (
                        <span className="text-muted-foreground text-sm">{units[0]?.label}</span>
                    ) : (
                        <ChoiceSelect
                            id={`${id}-unit`}
                            label={fill(t.unitOf, { field: field.label })}
                            value={unitValue}
                            choices={units}
                            invalid={false}
                            onChange={(value) => onChange(pair.unit.key, value)}
                        />
                    )}
                </div>
                {boundsLine ? <FieldDescription>{boundsLine}</FieldDescription> : null}
                <DecimalsLine field={field} values={values} />
                <UnlistedLine field={field} values={values} />
                <GoesLine field={field} values={values} draft={draft} replaced={replaced} />
                {error ? <FieldError>{error}</FieldError> : null}
            </Field>
        );
    }
    return (
        <>
            {field.inputs.map((input, index) => {
                // The one kind of a proportion its template allows is no choice to make.
                if (input.suffix === 'type' && input.choices.length === 1) return null;
                const error = errorOf(input);
                const inputId = index === 0 ? id : `${id}-${index}`;
                return (
                    <Field key={input.key} data-invalid={error ? true : undefined}>
                        <FieldLabel htmlFor={inputId}>
                            <span>
                                {label}
                                {field.inputs.length > 1 && input.suffix ? (
                                    <span className="text-muted-foreground font-normal">
                                        {' '}
                                        ({t.suffixes[input.suffix] ?? input.suffix})
                                    </span>
                                ) : null}
                            </span>
                        </FieldLabel>
                        {index === 0 ? statusSelect : null}
                        <Control
                            id={inputId}
                            input={input}
                            unlisted={field.unlisted}
                            value={values[input.key] ?? ''}
                            invalid={Boolean(error)}
                            onChange={(value) => onChange(input.key, value)}
                        />
                        {index === 0 && boundsLine ? <FieldDescription>{boundsLine}</FieldDescription> : null}
                        {index === field.inputs.length - 1 ? (
                            <>
                                <DecimalsLine field={field} values={values} />
                                <UnlistedLine field={field} values={values} />
                                <GoesLine field={field} values={values} draft={draft} replaced={replaced} />
                            </>
                        ) : null}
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
    draft = false,
    onChange,
}: Readonly<{
    form: TemplateForm;
    values: Values;
    errors: Partial<Record<string, string>>;
    /** Whether they are saved as a draft, which may lack what the template asks. */
    draft?: boolean;
    onChange: (key: string, value: string) => void;
}>) {
    const t = useViewerMessages().composeForm;
    const locale = useLocale();
    const { number } = useFormat();
    return (
        <>
            {form.groups.map((group, groupIndex) => (
                <Card key={`${group.name}-${groupIndex}`}>
                    <CardHeader className="flex flex-row flex-wrap items-baseline gap-2">
                        <CardTitle level={3} className="mr-auto min-w-0 wrap-anywhere">
                            {group.name}
                        </CardTitle>
                        {group.archetype ? (
                            <span className="text-muted-foreground min-w-0 font-mono text-xs wrap-anywhere">
                                {group.archetype}
                            </span>
                        ) : null}
                    </CardHeader>
                    <CardContent className="flex flex-col gap-4">
                        <div className="grid grid-cols-[repeat(auto-fit,minmax(13.75rem,1fr))] gap-4">
                            {group.fields.map((field, fieldIndex) => (
                                <TemplateField
                                    key={field.key}
                                    id={`field-${groupIndex}-${fieldIndex}`}
                                    field={field}
                                    beside={group.fields}
                                    values={values}
                                    errors={errors}
                                    draft={draft}
                                    onChange={onChange}
                                />
                            ))}
                        </div>
                        {/* Below the grid: a line over all its columns would keep the empty ones. */}
                        {group.more ? (
                            <p className="text-muted-foreground text-sm">
                                {counted(locale, group.more, t.more, number(group.more))}
                            </p>
                        ) : null}
                    </CardContent>
                </Card>
            ))}
        </>
    );
}
