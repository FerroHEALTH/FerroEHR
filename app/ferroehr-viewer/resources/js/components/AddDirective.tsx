// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Field,
    FieldDescription,
    FieldError,
    FieldGroup,
    FieldLabel,
    Input,
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
    Sheet,
    SheetContent,
    SheetDescription,
    SheetFooter,
    SheetHeader,
    SheetTitle,
    SwitchField,
    useFormat,
} from '@ferrohealth/ui';
import { useState, type FormEvent } from 'react';

import { DirectiveChoices } from '@/components/DirectiveChoices';
import { DirectiveParties } from '@/components/DirectiveParties';
import { useViewerMessages } from '@/lang';
import { useDirectiveWords } from '@/lib/access';
import { denies, type DirectiveCovers, type DirectiveRow } from '@/lib/directive';
import { fill } from '@/lib/format';
import type { DataChoices, DocumentKind, MarkChoice } from '@/types/view';

/** The kinds a directive of an EHR takes (draft access control, `ACCESS_DIRECTIVE.kind`). */
const KINDS = ['consent', 'restriction', 'opt_out', 'delegation'];

/** What a directive covers, in the form's order. */
const COVERS: DirectiveCovers[] = ['record', 'categories', 'sensitivities', 'kinds', 'documents'];

/** Nothing chosen yet, whatever the directive covers. */
const NOTHING = { documents: [], kinds: [], categories: [], sensitivities: [] };

const BLANK: DirectiveRow = {
    name: '',
    kind: 'consent',
    effect: 'permit',
    covers: 'record',
    ...NOTHING,
    storedFrom: '',
    storedUntil: '',
    names: [],
    except: [],
    from: '',
    until: '',
    emergency: false,
};

/** One value of a few, by its words. */
function Choose({
    id,
    label,
    line,
    values,
    value,
    disabled,
    onChange,
}: Readonly<{
    id: string;
    label: string;
    line?: string;
    values: { value: string; label: string }[];
    value: string;
    disabled?: boolean;
    onChange: (value: string) => void;
}>) {
    return (
        <Field>
            <FieldLabel htmlFor={id}>{label}</FieldLabel>
            <Select
                items={values}
                value={value}
                disabled={disabled}
                onValueChange={(next) => typeof next === 'string' && onChange(next)}
            >
                <SelectTrigger id={id} className="w-full">
                    <SelectValue />
                </SelectTrigger>
                <SelectContent>
                    {values.map((one) => (
                        <SelectItem key={one.value} value={one.value}>
                            {one.label}
                        </SelectItem>
                    ))}
                </SelectContent>
            </Select>
            {line ? <FieldDescription>{line}</FieldDescription> : null}
        </Field>
    );
}

/** Two days, the first and the last, with the message of a pair the wrong way round. */
function DayRange({
    id,
    labels,
    from,
    until,
    onChange,
}: Readonly<{
    id: string;
    labels: [string, string];
    from: string;
    until: string;
    onChange: (from: string, until: string) => void;
}>) {
    const t = useViewerMessages().access;
    const backwards = isBackwards(from, until);
    return (
        <div className="grid gap-4 sm:grid-cols-2">
            <Field>
                <FieldLabel htmlFor={`${id}-from`}>{labels[0]}</FieldLabel>
                <Input
                    id={`${id}-from`}
                    type="date"
                    value={from}
                    onChange={(event) => onChange(event.target.value, until)}
                />
            </Field>
            <Field data-invalid={backwards ? true : undefined}>
                <FieldLabel htmlFor={`${id}-until`}>{labels[1]}</FieldLabel>
                <Input
                    id={`${id}-until`}
                    type="date"
                    aria-invalid={backwards ? true : undefined}
                    value={until}
                    onChange={(event) => onChange(from, event.target.value)}
                />
                {backwards ? <FieldError>{t.directiveErrors.period}</FieldError> : null}
            </Field>
        </div>
    );
}

const isBackwards = (from = '', until = '') => from !== '' && until !== '' && until < from;

/**
 * The sheet that adds a directive: its name, kind and effect, the data it covers, whom it binds and
 * whom it leaves out, its period and whether an emergency overrides it. It offers what the CDR can
 * decide on and nothing else, so no directive rests on a text that covers nothing.
 */
export function AddDirective({
    open,
    onOpenChange,
    onAdd,
    documents,
    kinds,
    data,
}: Readonly<{
    open: boolean;
    onOpenChange: (open: boolean) => void;
    onAdd: (row: DirectiveRow) => void;
    documents: MarkChoice[];
    kinds: DocumentKind[];
    data: DataChoices;
}>) {
    const t = useViewerMessages().access;
    const d = useViewerMessages().directive;
    const words = useDirectiveWords();
    const { date, number } = useFormat();
    const [row, setRow] = useState<DirectiveRow>(BLANK);
    const change = (values: Partial<DirectiveRow>) => setRow({ ...row, ...values });
    const deny = row.effect === 'deny';
    const whole = row.kind === 'opt_out';
    const unfinished =
        row.name.trim() === '' ||
        isBackwards(row.from, row.until) ||
        isBackwards(row.storedFrom, row.storedUntil) ||
        (row.covers !== undefined && row.covers !== 'record' && row[row.covers]?.length === 0);
    // A policy that classifies nothing by sensitivity has none to offer.
    const offered = COVERS.filter((covers) => covers !== 'sensitivities' || data.sensitivities.length > 0);
    const held = (count: number) => (count === 0 ? d.heldNone : fill(d.held, { count: number(count) }));
    const submit = (event: FormEvent) => {
        event.preventDefault();
        if (unfinished) return;
        onAdd(row);
        setRow(BLANK);
        onOpenChange(false);
    };
    const choose = (kind: string) => {
        const must = denies(kind);
        setRow({
            ...row,
            kind,
            effect: must ? 'deny' : row.effect,
            // EHDS Art. 11(5) opens restricted data where a life is at stake, so that is where a restriction starts.
            emergency: kind === 'restriction',
            ...(kind === 'opt_out'
                ? { covers: 'record', ...NOTHING, storedFrom: '', storedUntil: '', names: [], except: [] }
                : {}),
        });
    };
    return (
        <Sheet open={open} onOpenChange={onOpenChange}>
            <SheetContent className="w-full sm:max-w-xl">
                <form onSubmit={submit} noValidate className="flex h-full min-h-0 flex-col">
                    <SheetHeader>
                        <SheetTitle>{t.addTitle}</SheetTitle>
                        <SheetDescription>{d.addLine}</SheetDescription>
                    </SheetHeader>
                    <FieldGroup className="flex-1 overflow-y-auto px-4 pb-4">
                        <Field>
                            <FieldLabel htmlFor="directive-name">{t.name}</FieldLabel>
                            <Input
                                id="directive-name"
                                autoComplete="off"
                                value={row.name}
                                onChange={(event) => change({ name: event.target.value })}
                            />
                            <FieldDescription>{d.nameLine}</FieldDescription>
                        </Field>
                        <Choose
                            id="directive-kind"
                            label={t.kind}
                            line={d.kindLines[row.kind ?? '']}
                            values={KINDS.map((value) => ({ value, label: words.kind(value) }))}
                            value={row.kind ?? ''}
                            onChange={choose}
                        />
                        {denies(row.kind) ? null : (
                            <Choose
                                id="directive-effect"
                                label={t.effect}
                                line={deny ? d.denyLine : undefined}
                                values={['permit', 'deny'].map((value) => ({ value, label: words.effect(value) }))}
                                value={row.effect ?? 'permit'}
                                onChange={(effect) =>
                                    change({
                                        effect,
                                        ...(effect === 'permit' ? { except: [], emergency: false } : {}),
                                    })
                                }
                            />
                        )}
                        {whole ? null : (
                            <>
                                <Choose
                                    id="directive-covers"
                                    label={t.covers}
                                    line={d.coversLines[row.covers ?? 'record']}
                                    values={offered.map((value) => ({ value, label: d.coversWords[value] ?? value }))}
                                    value={row.covers ?? 'record'}
                                    onChange={(covers) => change({ covers: covers as DirectiveCovers, ...NOTHING })}
                                />
                                {row.covers === 'documents' ? (
                                    <DirectiveChoices
                                        id="directive-documents"
                                        legend={d.documents}
                                        empty={d.noDocuments}
                                        choices={documents.map((one) => ({
                                            value: one.voId,
                                            label: one.name,
                                            hint: one.start ? date(one.start) : d.undated,
                                        }))}
                                        chosen={row.documents ?? []}
                                        onChange={(chosen) => change({ documents: chosen })}
                                    />
                                ) : null}
                                {row.covers === 'kinds' ? (
                                    <DirectiveChoices
                                        id="directive-kinds"
                                        legend={d.kinds}
                                        empty={d.noKinds}
                                        choices={kinds.map((one) => ({
                                            value: one.id,
                                            label: one.name,
                                            hint: held(one.held),
                                        }))}
                                        chosen={row.kinds ?? []}
                                        onChange={(chosen) => change({ kinds: chosen })}
                                    />
                                ) : null}
                                {row.covers === 'categories' || row.covers === 'sensitivities' ? (
                                    <DirectiveChoices
                                        key={row.covers}
                                        id="directive-data"
                                        legend={d.coversWords[row.covers] ?? row.covers}
                                        empty={d.noData}
                                        choices={data[row.covers].map((one) => ({
                                            value: one.id,
                                            label: words.data(one),
                                            hint: one.mapped ? held(one.held) : d.unmapped,
                                        }))}
                                        chosen={row[row.covers] ?? []}
                                        onChange={(chosen) =>
                                            change(
                                                row.covers === 'categories'
                                                    ? { categories: chosen }
                                                    : { sensitivities: chosen },
                                            )
                                        }
                                    />
                                ) : null}
                                <DayRange
                                    id="directive-stored"
                                    labels={[d.storedFromDay, d.storedUntilDay]}
                                    from={row.storedFrom ?? ''}
                                    until={row.storedUntil ?? ''}
                                    onChange={(storedFrom, storedUntil) => change({ storedFrom, storedUntil })}
                                />
                                <DirectiveParties
                                    id="directive-names"
                                    label={d.names}
                                    line={row.kind === 'restriction' ? d.namesNoneRestriction : d.namesNone}
                                    parties={row.names ?? []}
                                    onChange={(names) => change({ names })}
                                />
                                {deny ? (
                                    <DirectiveParties
                                        id="directive-except"
                                        label={d.except}
                                        line={d.exceptNone}
                                        parties={row.except ?? []}
                                        onChange={(except) => change({ except })}
                                    />
                                ) : null}
                            </>
                        )}
                        <DayRange
                            id="directive"
                            labels={[t.fromDay, t.untilDay]}
                            from={row.from ?? ''}
                            until={row.until ?? ''}
                            onChange={(from, until) => change({ from, until })}
                        />
                        {deny ? (
                            <SwitchField
                                name="directive-emergency"
                                label={t.emergencyOverrides}
                                checked={row.emergency}
                                onChange={(emergency) => change({ emergency })}
                            />
                        ) : null}
                    </FieldGroup>
                    <SheetFooter className="flex-row">
                        <Button type="submit" disabled={unfinished}>
                            {t.add}
                        </Button>
                        <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
                            {t.cancel}
                        </Button>
                    </SheetFooter>
                </form>
            </SheetContent>
        </Sheet>
    );
}
