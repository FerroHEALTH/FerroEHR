// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    DefinitionList,
    DropdownMenu,
    DropdownMenuContent,
    DropdownMenuItem,
    DropdownMenuTrigger,
    JsonBlock,
    SegmentedChoice,
    Tabs,
    TabsContent,
    TabsList,
    TabsTrigger,
    buttonVariants,
    useFormat,
    useLocale,
} from '@ferrohealth/ui';
import { Head, Link } from '@inertiajs/react';
import { ChevronDownIcon, Trash2Icon } from 'lucide-react';
import { useState } from 'react';

import { DeleteWithReason } from '@/components/DeleteWithReason';
import { FailureNote } from '@/components/FailureNote';
import { RecordHeader } from '@/components/RecordHeader';
import { useViewerMessages } from '@/lang';
import { compositionHref, recordHref } from '@/lib/ehr';
import { fill } from '@/lib/format';
import { magnitudeWriter } from '@/lib/magnitude';
import { readComposition, type Reading, type UnitSymbols } from '@/lib/rm';
import type { FrameProps } from '@/types/global';
import type { CompositionRow, Failure, Part, PatientRow, Revision, ShownVersion } from '@/types/view';

/** The formats the Document tab reads (`cdr::composition::Format`). */
const formats = ['json', 'xml', 'flat', 'structured'] as const;

/** A format of the Document tab. */
type Format = (typeof formats)[number];

/** A document read in one format, or how the read failed (`handlers::composition::Document`). */
type Document = { text: string | null; failure: Failure | null };

/** The compositions beside the one shown, grouped by the month of their start. */
function Nearby({
    ehrId,
    current,
    nearby,
}: Readonly<{ ehrId: string; current: string; nearby: Part<CompositionRow[]> }>) {
    const t = useViewerMessages().composition;
    const { moment } = useFormat();
    const locale = useLocale();
    if (nearby.state === 'failed') return <FailureNote failure={nearby.failure} />;
    const months = new Map<string, CompositionRow[]>();
    for (const row of nearby.value) {
        const month = row.start
            ? new Intl.DateTimeFormat(locale, { month: 'long', year: 'numeric', timeZone: 'UTC' }).format(
                  new Date(row.start),
              )
            : '';
        months.set(month, [...(months.get(month) ?? []), row]);
    }
    return (
        <nav aria-label={t.nearby} className="flex flex-col gap-4">
            {[...months.entries()].map(([month, rows]) => (
                <div key={month} className="flex flex-col gap-1">
                    <span className="text-muted-foreground px-2 text-xs font-medium">{month}</span>
                    {rows.map((row) =>
                        row.uid ? (
                            <Link
                                key={row.uid}
                                href={compositionHref(ehrId, row.uid)}
                                aria-current={row.uid === current ? 'page' : undefined}
                                className={[
                                    'hover:bg-muted flex flex-col rounded-md px-2 py-1.5 text-sm',
                                    row.uid === current && 'bg-muted font-medium',
                                ]
                                    .filter(Boolean)
                                    .join(' ')}
                            >
                                <span>{row.name ?? t.unnamed}</span>
                                <span className="text-muted-foreground text-xs">
                                    {[row.start ? moment(row.start) : null, row.composer].filter(Boolean).join(' · ')}
                                </span>
                            </Link>
                        ) : null,
                    )}
                </div>
            ))}
        </nav>
    );
}

/** The Reading tab: the context, each entry with its values, and the template and archetypes. */
function ReadingView({ reading }: Readonly<{ reading: Reading }>) {
    const t = useViewerMessages().composition;
    const { moment } = useFormat();
    const { facts } = reading;
    const context = [
        { id: 'setting', label: t.setting, value: facts.setting },
        { id: 'facility', label: t.facility, value: facts.facility },
        { id: 'composer', label: t.composer, value: facts.composer },
        { id: 'start', label: t.start, value: facts.start ? moment(facts.start) : null },
        { id: 'language', label: t.language, value: facts.language },
    ].filter((item): item is { id: string; label: string; value: string } => item.value !== null);
    return (
        <div className="flex flex-col gap-6">
            {context.length > 0 ? <DefinitionList items={context} /> : null}
            {reading.entries.map((entry, index) => (
                <section key={`${entry.title}-${index}`} className="flex flex-col gap-2">
                    <h3 className="text-base font-semibold">{entry.title || t.unnamed}</h3>
                    {entry.lines.length > 0 ? (
                        <DefinitionList
                            items={entry.lines.map((line, at) => ({
                                id: `${index}-${at}`,
                                label: line.label,
                                value: line.value,
                            }))}
                        />
                    ) : (
                        <p className="text-muted-foreground text-sm">{t.empty}</p>
                    )}
                </section>
            ))}
            <section className="flex flex-col gap-1">
                <h3 className="text-sm font-medium">{t.sources}</h3>
                <p className="text-muted-foreground font-mono text-[13px] break-all">
                    {[facts.template, facts.archetype, ...reading.archetypes].filter(Boolean).join(' · ')}
                </p>
            </section>
        </div>
    );
}

/** The Document tab: the composition in the format picked, read from the CDR when first picked. */
function DocumentView({ ehrId, uid, json }: Readonly<{ ehrId: string; uid: string; json: string }>) {
    const t = useViewerMessages().composition;
    const [format, setFormat] = useState<Format>('json');
    const [read, setRead] = useState<Partial<Record<Format, Document>>>({
        json: { text: JSON.stringify(JSON.parse(json), null, 2), failure: null },
    });
    const pick = (value: string) => {
        const next = formats.find((known) => known === value) ?? 'json';
        setFormat(next);
        if (read[next]) return;
        void fetch(`${compositionHref(ehrId, uid)}/document?format=${next}`, {
            headers: { accept: 'application/json' },
        })
            .then((response) => response.json() as Promise<Document>)
            .then((document) => setRead((known) => ({ ...known, [next]: document })));
    };
    const shown = read[format];
    const label = fill(t.documentLabel, { format: format.toUpperCase() });
    return (
        <div className="flex flex-col gap-4">
            <SegmentedChoice
                label={t.format}
                name="format"
                choices={formats.map((value) => ({ value, label: value.toUpperCase() }))}
                value={format}
                onChange={pick}
            />
            {!shown ? (
                <p className="text-muted-foreground text-sm" role="status">
                    {t.loading}
                </p>
            ) : shown.failure ? (
                <FailureNote failure={shown.failure} />
            ) : (
                <JsonBlock label={label} text={shown.text ?? ''} maxHeight="32rem" />
            )}
        </div>
    );
}

/** What a composition's More menu holds: its deletion, behind a confirmation that names it. */
function MoreActions({ ehrId, shown }: Readonly<{ ehrId: string; shown: ShownVersion }>) {
    const t = useViewerMessages().composition;
    const [deleting, setDeleting] = useState(false);
    return (
        <>
            <DropdownMenu>
                <DropdownMenuTrigger render={<Button type="button" variant="outline" size="sm" />}>
                    {t.more}
                    <ChevronDownIcon aria-hidden="true" />
                </DropdownMenuTrigger>
                <DropdownMenuContent align="start" className="w-auto">
                    <DropdownMenuItem variant="destructive" onClick={() => setDeleting(true)}>
                        <Trash2Icon aria-hidden="true" />
                        {t.delete}
                    </DropdownMenuItem>
                </DropdownMenuContent>
            </DropdownMenu>
            <DeleteWithReason
                href={compositionHref(ehrId, shown.uid)}
                title={fill(t.deleteTitle, { name: shown.name ?? t.unnamed })}
                description={fill(t.deleteLine, { number: shown.number ?? '' })}
                confirmLabel={t.delete}
                open={deleting}
                onOpenChange={setDeleting}
            />
        </>
    );
}

/**
 * One version of a composition: its name, template and version, its content read by template path
 * and its document in each format the CDR serves, beside the record's latest compositions.
 */
export default function RecordComposition({
    ehrId,
    record,
    composition,
    revisions,
    nearby,
    units,
    now,
}: Readonly<{
    ehrId: string;
    record: Part<PatientRow>;
    composition: Part<ShownVersion>;
    revisions: Part<Revision[]>;
    nearby: Part<CompositionRow[]>;
    units: UnitSymbols;
    now: string;
}>) {
    const t = useViewerMessages().composition;
    const { moment } = useFormat();
    const write = magnitudeWriter(useLocale());
    const shown = composition.state === 'read' ? composition.value : null;
    const reading = shown?.document ? readComposition(shown.document, units, write) : null;
    const latest = revisions.state === 'read' ? revisions.value[0]?.number : undefined;
    const line = [
        reading?.facts.template ? fill(t.templateLine, { template: reading.facts.template }) : null,
        reading?.facts.category,
        reading?.facts.start ? moment(reading.facts.start) : null,
        shown?.number && latest ? fill(t.versionOf, { number: shown.number, latest }) : null,
    ].filter(Boolean);
    return (
        <>
            <Head title={shown?.document === null ? t.deletedTitle : (shown?.name ?? t.unnamed)} />
            <div className="flex flex-col gap-6">
                <RecordHeader ehrId={ehrId} record={record} active="compositions" now={now} />
                <div className="grid gap-6 lg:grid-cols-[16rem_1fr]">
                    <aside className="order-last lg:order-first">
                        <Nearby ehrId={ehrId} current={shown?.uid ?? ''} nearby={nearby} />
                    </aside>
                    <Card className="min-w-0">
                        {composition.state === 'failed' ? (
                            <CardContent>
                                <FailureNote failure={composition.failure} />
                            </CardContent>
                        ) : (
                            <>
                                <CardHeader>
                                    <CardTitle className="text-lg">
                                        {composition.value.document === null
                                            ? t.deletedTitle
                                            : (composition.value.name ?? t.unnamed)}
                                    </CardTitle>
                                    <CardDescription>{line.join(' · ')}</CardDescription>
                                </CardHeader>
                                <CardContent className="flex flex-col gap-4">
                                    <div className="flex flex-wrap gap-2">
                                        <Link
                                            href={`${compositionHref(ehrId, composition.value.uid)}/versions`}
                                            className={buttonVariants({ variant: 'outline', size: 'sm' })}
                                        >
                                            {t.versions}
                                        </Link>
                                        {composition.value.document &&
                                        (latest === undefined || shown?.number === latest) ? (
                                            <Link
                                                href={`${compositionHref(ehrId, composition.value.uid)}/edit`}
                                                className={buttonVariants({ size: 'sm' })}
                                            >
                                                {t.edit}
                                            </Link>
                                        ) : null}
                                        {composition.value.document && composition.value.number === latest ? (
                                            <MoreActions ehrId={ehrId} shown={composition.value} />
                                        ) : null}
                                    </div>
                                    {composition.value.document && reading ? (
                                        <Tabs defaultValue="reading">
                                            <TabsList aria-label={t.views}>
                                                <TabsTrigger value="reading">{t.reading}</TabsTrigger>
                                                <TabsTrigger value="document">{t.document}</TabsTrigger>
                                            </TabsList>
                                            <TabsContent value="reading" className="pt-4">
                                                <ReadingView reading={reading} />
                                            </TabsContent>
                                            <TabsContent value="document" className="pt-4">
                                                <DocumentView
                                                    ehrId={ehrId}
                                                    uid={composition.value.uid}
                                                    json={composition.value.document}
                                                />
                                            </TabsContent>
                                        </Tabs>
                                    ) : (
                                        <p className="text-muted-foreground text-sm">{t.deleted}</p>
                                    )}
                                </CardContent>
                            </>
                        )}
                    </Card>
                </div>
            </div>
        </>
    );
}

RecordComposition.layout = (props: {
    record: Part<PatientRow>;
    ehrId: string;
    composition: Part<ShownVersion>;
}): FrameProps => ({
    crumbs: [
        { nav: 'patients', href: '/patients' },
        props.record.state === 'read' && props.record.value.name
            ? { title: props.record.value.name, href: recordHref(props.ehrId) }
            : { nav: 'record', href: recordHref(props.ehrId) },
        { nav: 'compositions', href: recordHref(props.ehrId, 'compositions') },
        props.composition.state === 'read' && props.composition.value.name
            ? { title: props.composition.value.name }
            : { nav: 'compositions' },
    ],
});
