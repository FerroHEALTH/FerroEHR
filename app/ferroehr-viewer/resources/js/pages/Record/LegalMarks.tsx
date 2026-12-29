// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Badge,
    Button,
    ConfirmDialog,
    DataTable,
    Field,
    FieldDescription,
    FieldError,
    FieldGroup,
    FieldLabel,
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
    Textarea,
    useFormat,
    type DataTableColumn,
    type PageSize,
} from '@ferrohealth/ui';
import { Head, useForm } from '@inertiajs/react';
import { useState, type ReactNode } from 'react';

import { AdministratorsOnly } from '@/components/AdministratorsOnly';
import { FailureNote } from '@/components/FailureNote';
import { HoldComposition } from '@/components/HoldComposition';
import { MarkedComposition, MarkFacts, type MarkCovers } from '@/components/MarkedComposition';
import { RecordHeader } from '@/components/RecordHeader';
import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { archivedSince, recordHref } from '@/lib/ehr';
import { useRecorded } from '@/lib/use-recorded';
import { fill } from '@/lib/format';
import { useReach } from '@/lib/reach';
import type { FrameProps } from '@/types/global';
import type { MarkChoice, Part, PatientRow } from '@/types/view';

/** One hold of the access-delay register (`views::marks::DelayRow`). */
type DelayRow = {
    covers: MarkCovers;
    basis: string;
    note: string | null;
    held: string;
    ends: string;
    ended: boolean;
    released: string | null;
};

/** The objection to research processing (`views::marks::ObjectionView`). */
type ObjectionView = { stands: boolean; objected: string | null; overridden: string | null };

/** One request of the restriction register (`views::marks::RestrictionRow`). */
type RestrictionRow = {
    covers: MarkCovers;
    ground: string;
    noted: boolean;
    placed: string;
    lifted: string | null;
};

/** The retention facts of a record (`views::marks::Retention`). */
type RetentionFacts = {
    jurisdiction: string | null;
    anchored: string | null;
    hold: string | null;
    holdGround: string | null;
    objectsHeld: number;
};

/** The page's props (`handlers::marks::show`). */
type Props = {
    ehrId: string;
    record: Part<PatientRow> | null;
    restrictions: Part<RestrictionRow[]>;
    objection: Part<ObjectionView>;
    delays: Part<DelayRow[]>;
    retention: Part<RetentionFacts>;
    compositions: Part<{ rows: MarkChoice[]; capped: boolean }>;
    now: string;
};

/** The grounds a restriction rests on, in the order of GDPR Art. 18(1). */
const GROUNDS = ['gdpr-18-1-a', 'gdpr-18-1-b', 'gdpr-18-1-c', 'gdpr-18-1-d', 'national'];

/** The value of a select or a form that names the whole record. */
const WHOLE = 'whole';

/** One mark's section: its heading, its one action, its legal line and its content. */
function Mark({
    title,
    action,
    line,
    children,
}: Readonly<{ title: string; action?: ReactNode; line: string; children: ReactNode }>) {
    return (
        <section className="flex flex-col gap-3">
            <div className="flex items-center gap-3">
                <h2 className="mr-auto text-base font-semibold">{title}</h2>
                {action}
            </div>
            <p className="text-muted-foreground text-[13px]">{line}</p>
            {children}
        </section>
    );
}

/** Facts drawn as a grid of a small label over its value. */
function Facts({ facts }: Readonly<{ facts: { id: string; label: string; value: ReactNode }[] }>) {
    return (
        <dl className="grid grid-cols-[repeat(auto-fit,minmax(180px,1fr))] gap-4">
            {facts.map((fact) => (
                <div key={fact.id} className="flex min-w-0 flex-col gap-0.5">
                    <dt className="text-muted-foreground text-xs">{fact.label}</dt>
                    <dd className="font-medium break-words">{fact.value}</dd>
                </div>
            ))}
        </dl>
    );
}

/** The dialog that places a restriction of processing, GDPR Art. 18. */
function PlaceRestriction({
    ehrId,
    compositions,
    limits,
    label,
    open,
    onOpenChange,
}: Readonly<{
    ehrId: string;
    compositions: MarkChoice[];
    /** Why no composition, or not every one, can be chosen, or null. */
    limits: string | null;
    label: (choice: MarkChoice) => string;
    open: boolean;
    onOpenChange: (open: boolean) => void;
}>) {
    const t = useViewerMessages().legalMarks;
    const form = useForm({ covers: WHOLE, ground: '', note: '' });
    const errors: Partial<Record<string, string>> = form.errors;
    const covers = [
        { value: WHOLE, label: t.whole },
        ...compositions.map((choice) => ({ value: choice.voId, label: label(choice) })),
    ];
    const grounds = GROUNDS.map((ground) => ({ value: ground, label: t.grounds[ground] ?? ground }));
    const submit = () => {
        form.transform((data) => ({ ...data, covers: data.covers === WHOLE ? '' : data.covers }));
        form.post(`${recordHref(ehrId, 'legal-marks')}/restriction`, {
            preserveScroll: true,
            onSuccess: () => {
                form.reset();
                onOpenChange(false);
            },
        });
    };
    return (
        <ConfirmDialog
            open={open}
            onOpenChange={onOpenChange}
            title={t.placeTitle}
            description={t.placeLine}
            confirmLabel={t.placeConfirm}
            onConfirm={submit}
            processing={form.processing}
        >
            <FieldGroup>
                <RefusalAlert code={errors.cdr} />
                <Field>
                    <FieldLabel htmlFor="restriction-covers">{t.covers}</FieldLabel>
                    <Select
                        items={covers}
                        value={form.data.covers}
                        onValueChange={(value) => form.setData('covers', String(value ?? WHOLE))}
                    >
                        <SelectTrigger id="restriction-covers" className="w-full">
                            <SelectValue />
                        </SelectTrigger>
                        <SelectContent>
                            {covers.map((item) => (
                                <SelectItem key={item.value} value={item.value}>
                                    {item.label}
                                </SelectItem>
                            ))}
                        </SelectContent>
                    </Select>
                    {limits ? <FieldDescription>{limits}</FieldDescription> : null}
                </Field>
                <Field data-invalid={errors.ground ? true : undefined}>
                    <FieldLabel htmlFor="restriction-ground">{t.ground}</FieldLabel>
                    <Select
                        items={grounds}
                        value={form.data.ground}
                        onValueChange={(value) => form.setData('ground', String(value ?? ''))}
                    >
                        <SelectTrigger
                            id="restriction-ground"
                            className="w-full"
                            aria-invalid={errors.ground ? true : undefined}
                        >
                            <SelectValue />
                        </SelectTrigger>
                        <SelectContent>
                            {grounds.map((item) => (
                                <SelectItem key={item.value} value={item.value}>
                                    {item.label}
                                </SelectItem>
                            ))}
                        </SelectContent>
                    </Select>
                    {errors.ground ? <FieldError>{t.groundError}</FieldError> : null}
                </Field>
                <Field data-invalid={errors.note ? true : undefined}>
                    <FieldLabel htmlFor="restriction-note">{t.note}</FieldLabel>
                    <Textarea
                        id="restriction-note"
                        value={form.data.note}
                        onChange={(event) => form.setData('note', event.target.value)}
                        maxLength={500}
                        aria-invalid={errors.note ? true : undefined}
                    />
                    {errors.note ? <FieldError>{t.noteError}</FieldError> : null}
                </Field>
            </FieldGroup>
        </ConfirmDialog>
    );
}

/** A write that names only a grain, confirmed in a dialog: a lift, a release or an objection. */
function Confirmed({
    href,
    covers,
    title,
    line,
    confirm,
    destructive,
    open,
    onOpenChange,
    children,
}: Readonly<{
    href: string;
    covers: string;
    title: string;
    line: string;
    confirm: string;
    destructive?: boolean;
    open: boolean;
    onOpenChange: (open: boolean) => void;
    /** What the write is about, drawn above the question's buttons. */
    children?: ReactNode;
}>) {
    const form = useForm({ covers });
    const errors: Partial<Record<string, string>> = form.errors;
    const submit = () => {
        form.transform(() => ({ covers }));
        form.post(href, { preserveScroll: true, onSuccess: () => onOpenChange(false) });
    };
    return (
        <ConfirmDialog
            open={open}
            onOpenChange={onOpenChange}
            title={title}
            description={line}
            confirmLabel={confirm}
            onConfirm={submit}
            destructive={destructive}
            processing={form.processing}
        >
            {children}
            <RefusalAlert code={errors.cdr} />
        </ConfirmDialog>
    );
}

/** What is open on the page: none, a dialog, or the confirmation of one row's write. */
type Open =
    | { dialog: 'none' | 'place' | 'object' | 'hold' }
    | { dialog: 'lift'; row: RestrictionRow }
    | { dialog: 'release'; row: DelayRow };

/**
 * A record's legal marks: the restriction register with its lifts, the objection to research
 * processing, the compositions held from the person and the retention facts, each write behind a
 * confirmation.
 */
export default function RecordLegalMarks({
    ehrId,
    record,
    restrictions,
    objection,
    delays,
    retention,
    compositions,
    now,
}: Readonly<Props>) {
    const { legalMarks: t, record: words } = useViewerMessages();
    const { date, number } = useFormat();
    const [open, setOpen] = useState<Open>({ dialog: 'none' });
    const [restrictionPage, setRestrictionPage] = useState<{ index: number; size: PageSize }>({
        index: 0,
        size: 25,
    });
    const [delayPage, setDelayPage] = useState<{ index: number; size: PageSize }>({ index: 0, size: 25 });
    const closed = (isOpen: boolean) => {
        if (!isOpen) setOpen({ dialog: 'none' });
    };
    const base = recordHref(ehrId, 'legal-marks');
    const archived = record !== null && archivedSince(record) !== null;
    const choices = compositions.state === 'read' ? compositions.value.rows : [];
    // Why no composition can be held, or that older ones are not offered.
    const offered = () => {
        if (compositions.state === 'failed') {
            const { status } = compositions.failure;
            return status === null ? t.choicesUnreadPlain : fill(t.choicesUnread, { status });
        }
        if (choices.length === 0) return archived ? t.choicesArchived : t.noChoices;
        return compositions.value.capped ? fill(t.choicesCapped, { count: number(choices.length) }) : null;
    };
    const limits = offered();
    const { day: startDay } = useRecorded();
    const choice = (item: MarkChoice) => (item.start ? `${item.name} · ${startDay(item.start)}` : item.name);
    const coverage = (covers: MarkCovers) => (
        <MarkedComposition ehrId={ehrId} covers={covers} unnamed={archived ? words.archivedName : t.unnamed} />
    );
    const groundOf = (row: RestrictionRow) => t.grounds[row.ground] ?? row.ground;
    const basisOf = (row: DelayRow) => (row.basis === 'category' ? t.byCategory : (row.note ?? t.none));
    const grain = (covers: MarkCovers) => (covers.kind === 'whole' ? '' : covers.voId);
    // On a phone the day stands under the first column, so it says which day it is; the table names
    // the column for a screen reader itself.
    const dated = (label: string, at: string) => (
        <>
            <span aria-hidden="true" className="sm:hidden">
                {label}{' '}
            </span>
            {date(at)}
        </>
    );
    const restrictionColumns: DataTableColumn<RestrictionRow>[] = [
        {
            id: 'ground',
            header: t.ground,
            cell: ({ row }) => (
                <span className="flex min-w-0 flex-col">
                    <span>{groundOf(row.original)}</span>
                    {row.original.noted ? <span className="text-muted-foreground text-xs">{t.noted}</span> : null}
                </span>
            ),
        },
        { id: 'covers', header: t.covers, meta: { phone: 'under' }, cell: ({ row }) => coverage(row.original.covers) },
        {
            id: 'placed',
            header: t.placed,
            cell: ({ row }) => dated(t.placed, row.original.placed),
            meta: { oneLine: true, phone: 'under' },
        },
        {
            id: 'lifted',
            header: t.lifted,
            cell: ({ row }) =>
                row.original.lifted ? date(row.original.lifted) : <Badge variant="outline">{t.open}</Badge>,
            meta: { oneLine: true },
        },
    ];
    const delayColumns: DataTableColumn<DelayRow>[] = [
        {
            id: 'composition',
            header: t.composition,
            cell: ({ row }) => coverage(row.original.covers),
        },
        {
            id: 'basis',
            header: t.basis,
            cell: ({ row }) => basisOf(row.original),
            meta: { phone: 'under' },
        },
        {
            id: 'held',
            header: t.heldSince,
            cell: ({ row }) => date(row.original.held),
            meta: { oneLine: true, phone: 'hide' },
        },
        {
            id: 'ends',
            header: t.ends,
            cell: ({ row }) => dated(t.ends, row.original.ends),
            meta: { oneLine: true, phone: 'under' },
        },
        {
            id: 'release',
            header: t.release,
            meta: { oneLine: true },
            cell: ({ row }) =>
                row.original.released ? (
                    <span className="text-muted-foreground">
                        {fill(t.released, { date: date(row.original.released) })}
                    </span>
                ) : row.original.ended ? (
                    <span className="text-muted-foreground">{t.holdEnded}</span>
                ) : (
                    <Button
                        variant="outline"
                        size="sm"
                        onClick={() => setOpen({ dialog: 'release', row: row.original })}
                    >
                        {t.releaseOpen}
                    </Button>
                ),
        },
    ];
    const { administrator } = useReach();
    const absent = (value: string | null) => value ?? t.none;
    if (!administrator) {
        return (
            <>
                <Head title={t.title} />
                <div className="flex flex-col gap-6">
                    <RecordHeader ehrId={ehrId} record={record} active="legalMarks" now={now} />
                    <AdministratorsOnly />
                </div>
            </>
        );
    }
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <RecordHeader ehrId={ehrId} record={record} active="legalMarks" now={now} />
                <p className="text-muted-foreground">{t.line}</p>
                <Mark
                    title={t.restriction}
                    line={t.restrictionLine}
                    action={
                        <Button variant="outline" onClick={() => setOpen({ dialog: 'place' })}>
                            {t.place}
                        </Button>
                    }
                >
                    {restrictions.state === 'failed' ? (
                        <FailureNote failure={restrictions.failure} />
                    ) : (
                        <DataTable
                            caption={t.restrictionCaption}
                            columns={restrictionColumns}
                            rows={restrictions.value.slice(
                                restrictionPage.index * restrictionPage.size,
                                (restrictionPage.index + 1) * restrictionPage.size,
                            )}
                            rowId={(row) => `${row.placed}:${grain(row.covers)}:${row.ground}`}
                            page={{ ...restrictionPage, total: restrictions.value.length }}
                            sorting={[]}
                            onPageChange={setRestrictionPage}
                            onSortingChange={() => undefined}
                            rowActions={(row) =>
                                row.lifted
                                    ? []
                                    : [
                                          {
                                              id: 'lift',
                                              label: t.lift,
                                              destructive: true,
                                              onSelect: () => setOpen({ dialog: 'lift', row }),
                                          },
                                      ]
                            }
                            empty={<p className="text-muted-foreground text-sm">{t.noRestriction}</p>}
                        />
                    )}
                </Mark>
                <Mark
                    title={t.objection}
                    line={t.objectionLine}
                    action={
                        <Button variant="outline" onClick={() => setOpen({ dialog: 'object' })}>
                            {t.record}
                        </Button>
                    }
                >
                    {objection.state === 'failed' ? (
                        <FailureNote failure={objection.failure} />
                    ) : (
                        <Facts
                            facts={[
                                {
                                    id: 'objection',
                                    label: t.objectionState,
                                    value: objection.value.stands ? (
                                        <Badge variant="outline">
                                            <span aria-hidden="true" className="size-2 rounded-full bg-orange-600" />
                                            {t.stands}
                                        </Badge>
                                    ) : (
                                        t.none
                                    ),
                                },
                                {
                                    id: 'objected',
                                    label: t.objected,
                                    value: objection.value.objected ? date(objection.value.objected) : t.none,
                                },
                                { id: 'override', label: t.override, value: absent(objection.value.overridden) },
                            ]}
                        />
                    )}
                </Mark>
                <Mark
                    title={t.delay}
                    line={t.delayLine}
                    action={
                        choices.length > 0 ? (
                            <Button variant="outline" onClick={() => setOpen({ dialog: 'hold' })}>
                                {t.holdOne}
                            </Button>
                        ) : undefined
                    }
                >
                    {limits ? <p className="text-muted-foreground text-sm">{limits}</p> : null}
                    {delays.state === 'failed' ? (
                        <FailureNote failure={delays.failure} />
                    ) : (
                        <DataTable
                            caption={t.delayCaption}
                            columns={delayColumns}
                            rows={delays.value.slice(
                                delayPage.index * delayPage.size,
                                (delayPage.index + 1) * delayPage.size,
                            )}
                            rowId={(row) => `${grain(row.covers)}:${row.ends}`}
                            page={{ ...delayPage, total: delays.value.length }}
                            sorting={[]}
                            onPageChange={setDelayPage}
                            onSortingChange={() => undefined}
                            empty={<p className="text-muted-foreground text-sm">{t.noDelay}</p>}
                        />
                    )}
                </Mark>
                <Mark title={t.retention} line={t.retentionLine}>
                    {retention.state === 'failed' ? (
                        <FailureNote failure={retention.failure} />
                    ) : (
                        <Facts
                            facts={[
                                {
                                    id: 'jurisdiction',
                                    label: t.jurisdiction,
                                    value: retention.value.jurisdiction ?? t.noAnchor,
                                },
                                {
                                    id: 'anchor',
                                    label: t.anchor,
                                    value: retention.value.anchored ? date(retention.value.anchored) : t.noAnchor,
                                },
                                {
                                    id: 'hold',
                                    label: t.ehrHold,
                                    value: retention.value.hold
                                        ? [date(retention.value.hold), retention.value.holdGround]
                                              .filter(Boolean)
                                              .join(', ')
                                        : t.none,
                                },
                                { id: 'held', label: t.objectsHeld, value: number(retention.value.objectsHeld) },
                            ]}
                        />
                    )}
                </Mark>
            </div>
            <PlaceRestriction
                ehrId={ehrId}
                compositions={choices}
                limits={limits}
                label={choice}
                open={open.dialog === 'place'}
                onOpenChange={closed}
            />
            <Confirmed
                href={`${base}/objection`}
                covers=""
                title={t.objectTitle}
                line={t.objectLine}
                confirm={t.objectConfirm}
                open={open.dialog === 'object'}
                onOpenChange={closed}
            />
            <HoldComposition
                ehrId={ehrId}
                compositions={choices}
                label={choice}
                open={open.dialog === 'hold'}
                onOpenChange={closed}
            />
            {open.dialog === 'lift' ? (
                <Confirmed
                    href={`${base}/restriction/lift`}
                    covers={grain(open.row.covers)}
                    title={t.liftTitle}
                    line={t.liftLine}
                    confirm={t.liftConfirm}
                    destructive
                    open
                    onOpenChange={closed}
                >
                    <MarkFacts
                        ehrId={ehrId}
                        covers={open.row.covers}
                        unnamed={archived ? words.archivedName : t.unnamed}
                        facts={[
                            { id: 'ground', label: t.ground, value: groundOf(open.row) },
                            { id: 'placed', label: t.placed, value: date(open.row.placed) },
                        ]}
                    />
                </Confirmed>
            ) : null}
            {open.dialog === 'release' ? (
                <Confirmed
                    href={`${base}/release`}
                    covers={grain(open.row.covers)}
                    title={t.releaseTitle}
                    line={t.releaseLine}
                    confirm={t.releaseConfirm}
                    open
                    onOpenChange={closed}
                >
                    <MarkFacts
                        ehrId={ehrId}
                        covers={open.row.covers}
                        unnamed={archived ? words.archivedName : t.unnamed}
                        facts={[
                            { id: 'basis', label: t.basis, value: basisOf(open.row) },
                            { id: 'held', label: t.heldSince, value: date(open.row.held) },
                            { id: 'ends', label: t.ends, value: date(open.row.ends) },
                        ]}
                    />
                </Confirmed>
            ) : null}
        </>
    );
}

RecordLegalMarks.layout = (props: Props): FrameProps => ({
    crumbs: [
        { nav: 'patients', href: '/patients' },
        props.record?.state === 'read' && props.record.value.name
            ? { title: props.record.value.name, href: recordHref(props.ehrId) }
            : { nav: 'record', href: recordHref(props.ehrId) },
        { nav: 'legalMarks' },
    ],
});
