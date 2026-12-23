// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Checkbox,
    Field,
    FieldDescription,
    FieldGroup,
    FieldLabel,
    FieldLegend,
    FieldSet,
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
} from '@ferrohealth/ui';
import { useState, type FormEvent, type ReactNode } from 'react';

import { useViewerMessages } from '@/lang';
import {
    blankDirective,
    type ClassificationRow,
    type DirectiveRow,
    type JustificationRow,
    type PolicyChoices,
    type RestrictionRow,
} from '@/lib/policy';

/** what an adding sheet is told: the codes it offers, whether it is open, and what to do with the row it makes. */
type Adding<Row> = Readonly<{
    choices: PolicyChoices;
    open: boolean;
    onOpenChange: (open: boolean) => void;
    onAdd: (row: Row) => void;
}>;

/** Whether `text` holds more than white space. */
const filled = (text: string) => text.trim() !== '';

/** Whether `text` is an openEHR archetype id, such as `openEHR-EHR-OBSERVATION.lab.v1`. */
const isArchetype = (text: string) => /^[^-\s.]+-[^-\s.]+-[^-\s.]+\.[^\s]+\.v[\d.]+$/.test(text.trim());

/** A sheet with a form that adds one item. */
function AddSheet({
    open,
    onOpenChange,
    title,
    line,
    ready,
    onSubmit,
    children,
}: Readonly<{
    open: boolean;
    onOpenChange: (open: boolean) => void;
    title: string;
    line: string;
    ready: boolean;
    onSubmit: () => void;
    children: ReactNode;
}>) {
    const t = useViewerMessages().policyEdit;
    const submit = (event: FormEvent) => {
        event.preventDefault();
        event.stopPropagation();
        if (!ready) return;
        onSubmit();
        onOpenChange(false);
    };
    return (
        <Sheet open={open} onOpenChange={onOpenChange}>
            <SheetContent size="md">
                <form onSubmit={submit} noValidate className="flex h-full flex-col">
                    <SheetHeader>
                        <SheetTitle>{title}</SheetTitle>
                        <SheetDescription>{line}</SheetDescription>
                    </SheetHeader>
                    <FieldGroup className="flex-1 overflow-y-auto px-4">{children}</FieldGroup>
                    <SheetFooter className="flex-row">
                        <Button type="submit" disabled={!ready}>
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

/** A labelled line of text. */
function TextField({
    id,
    label,
    line,
    value,
    onChange,
}: Readonly<{ id: string; label: string; line?: string; value: string; onChange: (value: string) => void }>) {
    return (
        <Field>
            <FieldLabel htmlFor={id}>{label}</FieldLabel>
            <Input id={id} autoComplete="off" value={value} onChange={(event) => onChange(event.target.value)} />
            {line ? <FieldDescription>{line}</FieldDescription> : null}
        </Field>
    );
}

/** A labelled choice of one code. */
function CodeSelect({
    id,
    label,
    codes,
    words,
    value,
    onChange,
}: Readonly<{
    id: string;
    label: string;
    codes: string[];
    words: Record<string, string>;
    value: string;
    onChange: (value: string) => void;
}>) {
    const items = codes.map((code) => ({ value: code, label: words[code] ?? code }));
    return (
        <Field>
            <FieldLabel htmlFor={id}>{label}</FieldLabel>
            <Select
                items={items}
                value={value}
                onValueChange={(next) => {
                    if (typeof next === 'string') onChange(next);
                }}
            >
                <SelectTrigger id={id} className="w-full">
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
        </Field>
    );
}

/** A set of codes to tick, each by its word. */
export function CodeSet({
    name,
    legend,
    line,
    codes,
    words,
    chosen,
    onChange,
}: Readonly<{
    name: string;
    legend: string;
    line?: string;
    codes: string[];
    words: Record<string, string>;
    chosen: string[];
    onChange: (chosen: string[]) => void;
}>) {
    return (
        <FieldSet>
            <FieldLegend variant="label">{legend}</FieldLegend>
            {line ? <FieldDescription>{line}</FieldDescription> : null}
            {codes.map((code) => (
                <Field key={code} orientation="horizontal">
                    <Checkbox
                        id={`${name}-${code}`}
                        checked={chosen.includes(code)}
                        onCheckedChange={(checked) =>
                            onChange(checked ? [...chosen, code] : chosen.filter((held) => held !== code))
                        }
                    />
                    <FieldLabel htmlFor={`${name}-${code}`} className="font-normal">
                        {words[code] ?? code}
                    </FieldLabel>
                </Field>
            ))}
        </FieldSet>
    );
}

/** Adds a ground outside the care relationship: its purposes and whether it is an emergency. */
export function AddJustification({ choices, open, onOpenChange, onAdd }: Adding<JustificationRow>) {
    const t = useViewerMessages().policyEdit;
    const blank: JustificationRow = { emergency: false, purposes: [] };
    const [row, setRow] = useState(blank);
    return (
        <AddSheet
            open={open}
            onOpenChange={onOpenChange}
            title={t.addGround}
            line={t.addGroundLine}
            ready={row.purposes.length > 0}
            onSubmit={() => {
                onAdd(row);
                setRow(blank);
            }}
        >
            <CodeSet
                name="purpose"
                legend={t.purposes}
                codes={choices.purposes}
                words={t.purposeWords}
                chosen={row.purposes}
                onChange={(purposes) => setRow({ ...row, purposes })}
            />
            <SwitchField
                name="ground-emergency"
                label={t.emergency}
                description={t.emergencyLine}
                checked={row.emergency}
                onChange={(emergency) => setRow({ ...row, emergency })}
            />
        </AddSheet>
    );
}

/** Adds a classification: a name, the archetype it covers and the confidentiality it gives. */
export function AddClassification({ choices, open, onOpenChange, onAdd }: Adding<ClassificationRow>) {
    const t = useViewerMessages().policyEdit;
    const blank: ClassificationRow = { name: '', archetype: '', level: 'R' };
    const [row, setRow] = useState(blank);
    return (
        <AddSheet
            open={open}
            onOpenChange={onOpenChange}
            title={t.addClassification}
            line={t.addClassificationLine}
            ready={filled(row.name) && isArchetype(row.archetype)}
            onSubmit={() => {
                onAdd(row);
                setRow(blank);
            }}
        >
            <TextField
                id="classification-name"
                label={t.name}
                value={row.name}
                onChange={(name) => setRow({ ...row, name })}
            />
            <TextField
                id="classification-archetype"
                label={t.archetype}
                line={t.archetypeLine}
                value={row.archetype}
                onChange={(archetype) => setRow({ ...row, archetype })}
            />
            <CodeSelect
                id="classification-level"
                label={t.level}
                codes={choices.levels}
                words={t.levelWords}
                value={row.level}
                onChange={(level) => setRow({ ...row, level })}
            />
        </AddSheet>
    );
}

/**
 * Adds a directive: a rule of the controller, or with `accepted` one a patient accepts by its
 * identifier. A restriction denies and an opt-out denies the whole record.
 */
export function AddDirective({
    choices,
    open,
    onOpenChange,
    onAdd,
    accepted,
}: Adding<DirectiveRow> & Readonly<{ accepted: boolean }>) {
    const t = useViewerMessages().policyEdit;
    const blank: DirectiveRow = { ...blankDirective, kind: accepted ? 'consent' : '' };
    const [row, setRow] = useState(blank);
    const denies = row.kind === 'restriction' || row.kind === 'opt_out';
    const whole = row.kind === 'opt_out';
    const prefix = accepted ? 'catalogue' : 'rule';
    return (
        <AddSheet
            open={open}
            onOpenChange={onOpenChange}
            title={accepted ? t.addCatalogue : t.addRule}
            line={accepted ? t.addCatalogueLine : t.addRuleLine}
            ready={
                filled(row.name) &&
                (!filled(row.archetype) || isArchetype(row.archetype)) &&
                (!accepted || filled(row.identifier))
            }
            onSubmit={() => {
                onAdd(row);
                setRow(blank);
            }}
        >
            <TextField
                id={`${prefix}-name`}
                label={t.name}
                value={row.name}
                onChange={(name) => setRow({ ...row, name })}
            />
            {accepted ? (
                <CodeSelect
                    id={`${prefix}-kind`}
                    label={t.kind}
                    codes={choices.kinds}
                    words={t.kindWords}
                    value={row.kind}
                    onChange={(kind) =>
                        setRow({
                            ...row,
                            kind,
                            effect: kind === 'restriction' || kind === 'opt_out' ? 'deny' : row.effect,
                            archetype: kind === 'opt_out' ? '' : row.archetype,
                        })
                    }
                />
            ) : null}
            {denies ? null : (
                <CodeSelect
                    id={`${prefix}-effect`}
                    label={t.effect}
                    codes={['deny', 'permit']}
                    words={t.effectWords}
                    value={row.effect}
                    onChange={(effect) => setRow({ ...row, effect })}
                />
            )}
            <CodeSelect
                id={`${prefix}-caller`}
                label={t.caller}
                codes={['', ...choices.callers]}
                words={t.callerWords}
                value={row.caller}
                onChange={(caller) => setRow({ ...row, caller })}
            />
            <CodeSet
                name={`${prefix}-operation`}
                legend={t.operations}
                line={t.operationsLine}
                codes={choices.operations}
                words={t.operationWords}
                chosen={row.operations}
                onChange={(operations) => setRow({ ...row, operations })}
            />
            {whole ? null : (
                <TextField
                    id={`${prefix}-archetype`}
                    label={t.archetype}
                    line={t.archetypeEmpty}
                    value={row.archetype}
                    onChange={(archetype) => setRow({ ...row, archetype })}
                />
            )}
            {accepted ? (
                <>
                    <TextField
                        id="catalogue-identifier"
                        label={t.identifier}
                        line={t.identifierLine}
                        value={row.identifier}
                        onChange={(identifier) => setRow({ ...row, identifier })}
                    />
                    <TextField
                        id="catalogue-issuer"
                        label={t.issuer}
                        value={row.issuer}
                        onChange={(issuer) => setRow({ ...row, issuer })}
                    />
                </>
            ) : null}
            <SwitchField
                name={`${prefix}-emergency`}
                label={t.emergencyOverride}
                description={t.emergencyOverrideLine}
                checked={row.emergency}
                onChange={(emergency) => setRow({ ...row, emergency })}
            />
        </AddSheet>
    );
}

/** Adds a restriction of the patient's view of the access log, with the law that lays it down. */
export function AddRestriction({ choices, open, onOpenChange, onAdd }: Adding<RestrictionRow>) {
    const t = useViewerMessages().policyEdit;
    const blank: RestrictionRow = { name: '', accessors: [], withheld: [], ground: '', terminology: '', code: '' };
    const [row, setRow] = useState(blank);
    return (
        <AddSheet
            open={open}
            onOpenChange={onOpenChange}
            title={t.addRestriction}
            line={t.addRestrictionLine}
            ready={
                [row.name, row.ground, row.terminology, row.code].every(filled) &&
                row.accessors.length > 0 &&
                row.withheld.length > 0
            }
            onSubmit={() => {
                onAdd(row);
                setRow(blank);
            }}
        >
            <TextField
                id="restriction-name"
                label={t.name}
                value={row.name}
                onChange={(name) => setRow({ ...row, name })}
            />
            <CodeSet
                name="accessor"
                legend={t.accessors}
                codes={choices.accessors}
                words={t.accessorWords}
                chosen={row.accessors}
                onChange={(accessors) => setRow({ ...row, accessors })}
            />
            <CodeSet
                name="withheld"
                legend={t.withheld}
                codes={choices.withheld}
                words={t.withheldWords}
                chosen={row.withheld}
                onChange={(withheld) => setRow({ ...row, withheld })}
            />
            <TextField
                id="restriction-ground"
                label={t.ground}
                line={t.groundLine}
                value={row.ground}
                onChange={(ground) => setRow({ ...row, ground })}
            />
            <TextField
                id="restriction-terminology"
                label={t.terminology}
                line={t.terminologyLine}
                value={row.terminology}
                onChange={(terminology) => setRow({ ...row, terminology })}
            />
            <TextField
                id="restriction-code"
                label={t.code}
                value={row.code}
                onChange={(code) => setRow({ ...row, code })}
            />
        </AddSheet>
    );
}
