// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Card,
    CardAction,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    Table,
    TableBody,
    TableCaption,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    buttonVariants,
    useFormat,
    useLocale,
} from '@ferrohealth/ui';
import { Head, Link } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { AboutNote } from '@/components/AboutNote';
import { CutNote } from '@/components/CutNote';
import { EmptyList } from '@/components/ArchivedNote';
import { DraftNote } from '@/components/DraftNote';
import { FailureNote } from '@/components/FailureNote';
import { useFiledUnder } from '@/components/FiledUnder';
import { OverFinished, type Unfinished } from '@/components/OverFinished';
import { ListLacks } from '@/components/LeftOutNote';
import { RecordHeader } from '@/components/RecordHeader';
import { StatedList } from '@/components/StatedList';
import { ComposedTime } from '@/components/ComposedTime';
import { VitalSigns } from '@/components/VitalSigns';
import { useViewerMessages } from '@/lang';
import { isActiveOrder, isOpenOrder, orderStatus, problemsIn, useEnded, useOnset } from '@/lib/clinical';
import { useRecorded } from '@/lib/use-recorded';
import { archivedSince, compositionHref, recordHref } from '@/lib/ehr';
import { counted, fill } from '@/lib/format';
import { useWriter } from '@/lib/writer';
import type { FrameProps } from '@/types/global';
import type {
    About,
    Draft,
    Lacking,
    Order,
    Part,
    PatientRow,
    Problem,
    Reading,
    Sections,
    Statement,
    Writer,
} from '@/types/view';

/** A composition of the recent list (`views::record::Recent`). */
type Recent = {
    composition: string | null;
    draft: Draft | null;
    name: string | null;
    composer: Writer | null;
    start: string | null;
    committed: string | null;
};

/** An entry a rail card draws: what it names and the details beside it. */
type Item = {
    about: About | null;
    composition: string | null;
    draft: Draft | null;
    title: string | null;
    details: string[];
    /** When its composition started and was committed, for a card that dates its entries. */
    dated?: Dated;
};

/** When the context of an entry's composition started, and when its version was committed. */
type Dated = { start: string | null; committed: string | null };

/** An allergy or intolerance (`views::record::Item`). */
type Allergy = Item & Dated & { certainty: Certainty | null; sections: Sections };

/** What the status of an allergy says (`views::record::Certainty`). */
type Certainty = 'unconfirmed' | 'suspected' | 'likely' | 'confirmed' | 'resolved' | 'refuted';

/** An allergy that is no risk any more, by its own status. */
type PastAllergy = Allergy & { certainty: 'resolved' | 'refuted' };

/** Whether an allergy is no risk any more, by its own status. */
const isPast = (row: Allergy): row is PastAllergy => row.certainty === 'resolved' || row.certainty === 'refuted';

/** The summary's lists (`views::record::Summary`). */
type Summary = {
    total: Part<number>;
    drafts: Part<Unfinished[]>;
    moreDrafts: boolean;
    recent: Part<Recent[]>;
    problems: Part<Problem[]>;
    medication: Part<Order[]>;
    unnamedSteps: number;
    allergies: Part<Allergy[]>;
    stated: Part<{ allergies: Statement[]; unavailable: Statement[] }>;
    vitals: Part<Reading[]>;
    cut: { problems: boolean; medication: boolean; allergies: boolean; stated: boolean };
};

/** The most entries a rail card shows; the rest are a click on its All link away. */
const RAIL = 5;

/** The link of a rail card to the full list. */
type All = { href: string; text: string; label: string };

/** One list of the summary's rail as a card: its heading, its count line and its entries, or how its read failed. */
function Rail({
    title,
    record,
    part,
    none,
    line,
    all,
    past,
    cut,
}: Readonly<{
    title: string;
    record: Part<PatientRow>;
    part: Part<Item[]>;
    none: string;
    line?: string;
    all?: All;
    past?: ReactNode;
    cut: Part<unknown[]> | null;
}>) {
    const t = useViewerMessages().summary;
    let body: ReactNode;
    if (part.state === 'failed') body = <FailureNote failure={part.failure} />;
    else if (part.value.length === 0) body = <EmptyList record={record} none={none} />;
    else
        body = (
            <ul className="flex flex-col gap-3">
                {part.value.map((item, index) => (
                    <li key={index} className="flex flex-col">
                        <span className="text-sm font-medium">{item.title ?? t.unnamed}</span>
                        <DraftNote draft={item.draft} />
                        <AboutNote about={item.about} />
                        {item.details.length > 0 ? (
                            <span className="text-muted-foreground text-sm">{item.details.join(' · ')}</span>
                        ) : null}
                        {item.dated ? (
                            <span className="text-muted-foreground text-sm">
                                <ComposedTime start={item.dated.start} committed={item.dated.committed} />
                            </span>
                        ) : null}
                    </li>
                ))}
            </ul>
        );
    return (
        <Card>
            <CardHeader>
                <CardTitle>{title}</CardTitle>
                {line ? <CardDescription>{line}</CardDescription> : null}
                {all ? (
                    <CardAction>
                        <Link
                            href={all.href}
                            className={buttonVariants({ variant: 'ghost', size: 'sm' })}
                            aria-label={all.label}
                        >
                            {all.text}
                        </Link>
                    </CardAction>
                ) : null}
            </CardHeader>
            <CardContent className="flex flex-col gap-3">
                {body}
                {past}
                <CutNote cut={cut?.state === 'read'} count={cut?.state === 'read' ? cut.value.length : 0} />
            </CardContent>
        </Card>
    );
}

/**
 * The allergies that are no risk any more, under those that are: each line opens with what its
 * status says, so none reads as an allergy.
 */
function PastAllergies({ rows }: Readonly<{ rows: PastAllergy[] }>) {
    const t = useViewerMessages().summary;
    const filedUnder = useFiledUnder();
    if (rows.length === 0) return null;
    return (
        <ul className="text-muted-foreground flex flex-col gap-2 border-t pt-3 text-sm">
            {rows.map((row, index) => (
                <li key={index} className="flex flex-col">
                    <span>
                        {[
                            fill(t.pastAllergy[row.certainty], { substance: row.title ?? t.unnamed }),
                            ...row.details,
                            filedUnder(row.sections),
                        ]
                            .filter((words) => words !== null)
                            .join(' · ')}
                    </span>
                    <DraftNote draft={row.draft} />
                    <AboutNote about={row.about} />
                    <span>
                        <ComposedTime start={row.start} committed={row.committed} />
                    </span>
                </li>
            ))}
        </ul>
    );
}

/**
 * What the record states about allergies as a whole, under the allergies it holds: both are shown, and
 * neither is judged by the other. A read that failed says so, since the record can state something.
 */
function StatedAllergies({ stated, cut }: Readonly<{ stated: Summary['stated']; cut: boolean }>) {
    const t = useViewerMessages().summary;
    const { number } = useFormat();
    if (stated.state === 'failed')
        return (
            <div className="flex flex-col gap-2 border-t pt-3">
                <p className="text-sm">{t.statedUnread}</p>
                <FailureNote failure={stated.failure} />
            </div>
        );
    const { allergies, unavailable } = stated.value;
    if (allergies.length === 0 && !cut) return null;
    return (
        <div className="flex flex-col gap-2 border-t pt-3">
            {allergies.length > 0 ? (
                <>
                    <p className="text-muted-foreground text-sm">{t.stated}</p>
                    <StatedList rows={allergies} label={t.stated} />
                </>
            ) : null}
            {cut ? (
                <p role="note" className="text-sm font-medium">
                    {fill(t.statedCut, { count: number(allergies.length + unavailable.length) })}
                </p>
            ) : null}
        </div>
    );
}

/** The part `part` with each of its rows mapped by `map`, a failed read kept as it is. */
function mapPart<T, U>(part: Part<T[]>, map: (rows: T[]) => U[]): Part<U[]> {
    return part.state === 'failed' ? part : { state: 'read', value: map(part.value) };
}

/**
 * A record's summary: its allergies first, then its latest compositions beside the problems and the
 * medication the record holds, each read by AQL over the archetype it names.
 */
export default function RecordSummary({
    ehrId,
    leftOut,
    record,
    summary,
    now,
}: Readonly<{
    ehrId: string;
    record: Part<PatientRow>;
    leftOut: Part<Lacking>;
    summary: Summary;
    now: string;
}>) {
    const t = useViewerMessages().summary;
    const { number } = useFormat();
    const { written } = useRecorded();
    const { committed } = useViewerMessages().composed;
    const composedAt = (row: Recent) => {
        if (row.start) return written(row.start);
        return row.committed ? `${committed} ${written(row.committed)}` : '';
    };
    const onset = useOnset();
    const ended = useEnded();
    const { standings } = useViewerMessages().problems;
    const { writer } = useWriter();
    const locale = useLocale();
    const title = record.state === 'read' ? (record.value.name ?? t.unnamedRecord) : t.unnamedRecord;
    const { recent } = summary;
    const problemRows = summary.problems.state === 'read' ? summary.problems.value : [];
    const orderRows = summary.medication.state === 'read' ? summary.medication.value : [];
    const activeOrders = orderRows.filter((order) => isActiveOrder(order, now)).length;
    const own = <T extends { about: About | null }>(rows: T[]) => rows.filter((row) => row.about === null);
    const others = (rows: { about: About | null }[]) => {
        const count = rows.length - own(rows).length;
        return count === 0 ? null : counted(locale, count, t.others, number(count));
    };
    const unnamed = summary.unnamedSteps;
    // A count stands only when the list was read whole, which none of an archived record is.
    const whole = (cut: boolean) => !cut && archivedSince(record) === null;
    const held = summary.total.state === 'read' && whole(false) ? summary.total.value : null;
    const total = (part: Part<unknown[]>, cut: boolean, words: string) =>
        part.state === 'read' && whole(cut) ? fill(words, { count: number(part.value.length) }) : null;
    const said = (parts: (string | null)[]) => parts.filter((part) => part !== null).join(' · ') || undefined;
    const problemLine = said([
        problemRows.length > 0 && whole(summary.cut.problems)
            ? (['open', 'history', 'ended'] as const)
                  .map((list) => ({ list, count: problemsIn(problemRows, list).length }))
                  .filter(({ list, count }) => list !== 'history' || count > 0)
                  .map(({ list, count }) => fill(t.problemLists[list], { count: number(count) }))
                  .join(', ')
            : null,
        others(problemRows),
    ]);
    const filedUnder = useFiledUnder();
    const detailed = (...details: (string | null)[]) => details.filter((detail) => detail !== null);
    const { noDirections, states, unnamedSteps } = useViewerMessages().medication;
    const orderLine = said([
        orderRows.length > 0 && whole(summary.cut.medication)
            ? fill(t.medicationLine, { active: number(activeOrders) })
            : null,
        others(orderRows),
        unnamed > 0 ? counted(locale, unnamed, unnamedSteps, number(unnamed)) : null,
    ]);
    const problems = mapPart(summary.problems, (rows) =>
        problemsIn(rows, 'open')
            .slice(0, RAIL)
            .map((row) => ({
                about: row.about,
                composition: row.composition,
                draft: row.draft,
                title: row.name,
                details: detailed(
                    row.standing === 'relapsed' || row.standing === 'remission' ? standings[row.standing] : null,
                    ended(row),
                    row.onset ? onset(row.onset) : null,
                    filedUnder(row.sections),
                ),
            })),
    );
    const medication = mapPart(summary.medication, (rows) =>
        rows
            .filter((order) => isOpenOrder(order, now))
            .slice(0, RAIL)
            .map((row) => ({
                about: row.about,
                composition: row.composition,
                draft: row.draft,
                title: row.medication,
                details: detailed(
                    isActiveOrder(row, now) ? null : states[orderStatus(row, now)],
                    row.directions ?? row.narrative ?? noDirections,
                    row.route,
                    filedUnder(row.sections),
                ),
            })),
    );
    const pastAllergies = summary.allergies.state === 'read' ? summary.allergies.value.filter(isPast) : [];
    const allergies = mapPart(summary.allergies, (rows) =>
        rows
            .filter((row) => !isPast(row))
            .map((row) => ({
                ...row,
                details: detailed(
                    row.certainty === 'unconfirmed' || row.certainty === 'suspected' || row.certainty === 'likely'
                        ? t.certainties[row.certainty]
                        : null,
                    ...row.details,
                    filedUnder(row.sections),
                ),
                dated: { start: row.start, committed: row.committed },
            })),
    );
    const stated = summary.stated.state === 'read' ? summary.stated.value : null;
    // Only a whole read of the statements that held none can say that the record states none.
    const noAllergies =
        stated !== null && stated.allergies.length === 0 && !summary.cut.stated ? t.nothingStated : t.noAllergies;
    return (
        <>
            <Head title={title} />
            <div className="flex flex-col gap-6">
                <RecordHeader ehrId={ehrId} record={record} active="summary" now={now} />
                <ListLacks ehrId={ehrId} leftOut={leftOut} />
                <OverFinished ehrId={ehrId} drafts={summary.drafts} more={summary.moreDrafts} />
                {/* The allergies come first in the page, as on a phone, and head the rail beside the rest on a wide screen. */}
                <div className="grid gap-6 lg:grid-cols-3 lg:grid-rows-[auto_1fr]">
                    <div className="flex min-w-0 flex-col gap-6 lg:col-start-3">
                        <Rail
                            title={t.allergies}
                            record={record}
                            part={allergies}
                            none={pastAllergies.length > 0 ? t.noActiveAllergies : noAllergies}
                            past={
                                <>
                                    <StatedAllergies stated={summary.stated} cut={summary.cut.stated} />
                                    <PastAllergies rows={pastAllergies} />
                                </>
                            }
                            cut={summary.cut.allergies ? summary.allergies : null}
                        />
                        {stated !== null && stated.unavailable.length > 0 ? (
                            <Card>
                                <CardHeader>
                                    <CardTitle>{t.unavailable}</CardTitle>
                                </CardHeader>
                                <CardContent className="flex flex-col gap-3">
                                    <StatedList rows={stated.unavailable} label={t.unavailable} />
                                </CardContent>
                            </Card>
                        ) : null}
                    </div>
                    <div className="flex min-w-0 flex-col gap-6 lg:col-span-2 lg:col-start-1 lg:row-span-2 lg:row-start-1">
                        <VitalSigns ehrId={ehrId} record={record} vitals={summary.vitals} />
                        <Card className="min-w-0">
                            <CardHeader>
                                <CardTitle>{t.recent}</CardTitle>
                                <CardAction>
                                    <Link
                                        href={recordHref(ehrId, 'compositions')}
                                        className={buttonVariants({ variant: 'ghost', size: 'sm' })}
                                        aria-label={
                                            held === null ? t.allOpen : fill(t.allLabel, { count: number(held) })
                                        }
                                    >
                                        {held === null ? t.allPlain : fill(t.all, { count: number(held) })}
                                    </Link>
                                </CardAction>
                            </CardHeader>
                            <CardContent>
                                {recent.state === 'failed' ? (
                                    <FailureNote failure={recent.failure} />
                                ) : recent.value.length === 0 ? (
                                    <EmptyList record={record} none={t.noCompositions} />
                                ) : (
                                    <Table>
                                        <TableCaption className="sr-only">{t.recent}</TableCaption>
                                        <TableHeader>
                                            <TableRow>
                                                <TableHead>{t.composition}</TableHead>
                                                <TableHead phone="under">{t.composer}</TableHead>
                                                <TableHead phone="under">{t.time}</TableHead>
                                            </TableRow>
                                        </TableHeader>
                                        <TableBody>
                                            {recent.value.map((row, index) => (
                                                <TableRow key={row.composition ?? index}>
                                                    <TableCell
                                                        className="font-medium"
                                                        under={[
                                                            {
                                                                label: t.time,
                                                                value: composedAt(row),
                                                            },
                                                            { label: t.composer, value: writer(row.composer) },
                                                        ]}
                                                    >
                                                        <span className="flex flex-col items-start gap-1">
                                                            {row.composition ? (
                                                                <Link
                                                                    href={compositionHref(ehrId, row.composition)}
                                                                    className="hover:underline"
                                                                >
                                                                    {row.name ?? t.unnamed}
                                                                </Link>
                                                            ) : (
                                                                (row.name ?? t.unnamed)
                                                            )}
                                                            <DraftNote draft={row.draft} />
                                                        </span>
                                                    </TableCell>
                                                    <TableCell phone="under">{writer(row.composer)}</TableCell>
                                                    <TableCell phone="under" oneLine className="text-muted-foreground">
                                                        <ComposedTime start={row.start} committed={row.committed} />
                                                    </TableCell>
                                                </TableRow>
                                            ))}
                                        </TableBody>
                                    </Table>
                                )}
                            </CardContent>
                        </Card>
                    </div>
                    <aside className="flex min-w-0 flex-col gap-6 lg:col-start-3">
                        <Rail
                            title={t.problems}
                            record={record}
                            part={problems}
                            none={problemRows.length > 0 ? t.noOpenProblems : t.noProblems}
                            cut={summary.cut.problems ? summary.problems : null}
                            line={problemLine}
                            all={{
                                href: recordHref(ehrId, 'problems'),
                                text: total(summary.problems, summary.cut.problems, t.all) ?? t.allPlain,
                                label:
                                    total(summary.problems, summary.cut.problems, t.allProblems) ??
                                    `${t.allPlain}: ${t.problems}`,
                            }}
                        />
                        <Rail
                            title={t.medication}
                            record={record}
                            part={medication}
                            none={orderRows.length > 0 ? t.noActiveMedication : t.noMedication}
                            cut={summary.cut.medication ? summary.medication : null}
                            line={orderLine}
                            all={{
                                href: recordHref(ehrId, 'medication'),
                                text: total(summary.medication, summary.cut.medication, t.all) ?? t.allPlain,
                                label:
                                    total(summary.medication, summary.cut.medication, t.allMedication) ??
                                    `${t.allPlain}: ${t.medication}`,
                            }}
                        />
                    </aside>
                </div>
            </div>
        </>
    );
}

RecordSummary.layout = (props: { record: Part<PatientRow> }): FrameProps => ({
    crumbs: [
        { nav: 'patients', href: '/patients' },
        props.record.state === 'read' && props.record.value.name
            ? { title: props.record.value.name }
            : { nav: 'record' },
    ],
});
