// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Badge,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    DefinitionList,
    LoggedNote,
    Table,
    TableBody,
    TableCaption,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
    useLocale,
    type Definition,
} from '@ferrohealth/ui';
import { Head, Link } from '@inertiajs/react';
import { ChevronLeft } from 'lucide-react';

import { FailureNote } from '@/components/FailureNote';
import { RecordHeader } from '@/components/RecordHeader';
import { useViewerMessages } from '@/lang';
import { useLogWords } from '@/lib/access-log';
import { recordHref } from '@/lib/ehr';
import { fill } from '@/lib/format';
import type { FrameProps } from '@/types/global';
import type { LogCoded, LogRow, Part, PatientRow } from '@/types/view';

/** One record of the access log, as its page draws it (`views::access_log::Record`). */
type LogRecord =
    | ({
          kind: 'entry';
          operation: string | null;
          refusal: LogCoded | null;
          purposes: string[];
          authorisations: LogCoded[];
          careRole: LogCoded | null;
          client: string | null;
          requestId: string | null;
      } & LogRow)
    | { kind: 'tombstone'; uid: string; recorded: string; removed: string; grounds: string[] };

/** The page's props (`handlers::access_log::show`). */
type Props = {
    ehrId: string;
    record: Part<PatientRow> | null;
    entry: Part<LogRecord>;
    now: string;
};

/** `text` with its first letter in upper case, as a heading opens. */
function capitalised(text: string, locale: string): string {
    return text.charAt(0).toLocaleUpperCase(locale) + text.slice(1);
}

/** The entry's facts: who accessed, for what and on what ground, and how the request came in. */
function Happened({ entry }: Readonly<{ entry: Extract<LogRecord, { kind: 'entry' }> }>) {
    const t = useViewerMessages().accessLogEntry;
    const words = useLogWords();
    const ground = [
        ...entry.authorisations.map((authorisation) => authorisation.rubric),
        entry.careRole ? `${entry.careRole.rubric} (${entry.careRole.code})` : null,
    ].filter((part): part is string => part !== null);
    const items: (Definition | null)[] = [
        { id: 'accessor', label: t.accessor, value: words.who(entry.accessor) },
        { id: 'kind', label: t.kind, value: words.kind(entry.accessor.kind) },
        entry.accessor.roles.length > 0 ? { id: 'role', label: t.role, value: entry.accessor.roles.join(', ') } : null,
        entry.accessor.provider ? { id: 'organisation', label: t.organisation, value: entry.accessor.provider } : null,
        ground.length > 0 ? { id: 'ground', label: t.ground, value: ground.join(', ') } : null,
        entry.purposes.length > 0 ? { id: 'purpose', label: t.purpose, value: entry.purposes.join(', ') } : null,
        { id: 'action', label: t.action, value: words.action(entry.action) },
        entry.operation ? { id: 'operation', label: t.operation, value: entry.operation } : null,
        entry.refusal ? { id: 'refusal', label: t.refusal, value: entry.refusal.rubric } : null,
        entry.client ? { id: 'client', label: t.client, value: entry.client } : null,
        entry.requestId
            ? { id: 'request', label: t.requestId, value: <code className="font-mono text-xs">{entry.requestId}</code> }
            : null,
    ];
    return (
        <Card className="min-w-0">
            <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-2">
                <CardTitle level={3}>{t.happened}</CardTitle>
                <Badge variant={entry.outcome.code === 'granted' ? 'outline' : 'destructive'}>
                    {words.outcome(entry.outcome)}
                </Badge>
            </CardHeader>
            <CardContent>
                <DefinitionList items={items.filter((item): item is Definition => item !== null)} />
            </CardContent>
        </Card>
    );
}

/** The items the access reached, each with its template and version. */
function Reached({ entry }: Readonly<{ entry: Extract<LogRecord, { kind: 'entry' }> }>) {
    const t = useViewerMessages().accessLogEntry;
    const words = useLogWords();
    return (
        <Card className="min-w-0">
            <CardHeader>
                <CardTitle level={3}>{t.reachedTitle}</CardTitle>
            </CardHeader>
            <CardContent>
                {entry.reached.length === 0 ? (
                    <p className="text-muted-foreground text-sm">{t.nothing}</p>
                ) : (
                    <Table>
                        <TableCaption className="sr-only">{t.reachedCaption}</TableCaption>
                        <TableHeader>
                            <TableRow>
                                <TableHead>{t.object}</TableHead>
                                <TableHead>{t.template}</TableHead>
                                <TableHead>{t.version}</TableHead>
                                <TableHead>{t.delivered}</TableHead>
                            </TableRow>
                        </TableHeader>
                        <TableBody>
                            {entry.reached.map((item, index) => (
                                <TableRow key={`${index} ${item.version ?? ''}`}>
                                    <TableCell oneLine>{words.type(item.rmType) ?? t.notApplicable}</TableCell>
                                    <TableCell>{item.template ?? t.notApplicable}</TableCell>
                                    <TableCell oneLine>
                                        {item.version ? (
                                            <code className="font-mono text-xs" title={item.version}>
                                                {`v${item.version.split('::').at(-1) ?? ''}`}
                                            </code>
                                        ) : (
                                            t.notApplicable
                                        )}
                                    </TableCell>
                                    <TableCell oneLine>{item.delivered ? t.yes : t.no}</TableCell>
                                </TableRow>
                            ))}
                        </TableBody>
                    </Table>
                )}
            </CardContent>
        </Card>
    );
}

/**
 * One record of a record's access log: an entry with who accessed, on what ground and how it
 * ended, and the items it reached; or the tombstone of an entry whose retention ended.
 */
export default function RecordAccessLogEntry({ ehrId, record, entry, now }: Readonly<Props>) {
    const t = useViewerMessages().accessLogEntry;
    const words = useLogWords();
    const { moment } = useFormat();
    const locale = useLocale();
    const body = () => {
        if (entry.state === 'failed') return <FailureNote failure={entry.failure} />;
        const shown = entry.value;
        if (shown.kind === 'tombstone') {
            return (
                <Card className="min-w-0">
                    <CardHeader>
                        <CardTitle>{t.tombstoneTitle}</CardTitle>
                    </CardHeader>
                    <CardContent className="flex flex-col gap-4">
                        <p className="text-muted-foreground text-sm">
                            {fill(t.tombstoneLine, {
                                recorded: moment(shown.recorded),
                                removed: moment(shown.removed),
                            })}
                        </p>
                        <DefinitionList
                            items={[{ id: 'grounds', label: t.removalGrounds, value: shown.grounds.join(', ') }]}
                        />
                    </CardContent>
                </Card>
            );
        }
        return (
            <>
                <h2 className="text-lg font-semibold">
                    {fill(t.heading, {
                        action: capitalised(words.action(shown.action), locale),
                        who: words.who(shown.accessor),
                        date: moment(shown.recorded),
                    })}
                </h2>
                <div className="grid gap-6 lg:grid-cols-2">
                    <Happened entry={shown} />
                    <Reached entry={shown} />
                </div>
                <LoggedNote>{t.logged}</LoggedNote>
            </>
        );
    };
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <RecordHeader ehrId={ehrId} record={record} active="accessLog" now={now} />
                <Link
                    href={recordHref(ehrId, 'access-log')}
                    className="text-muted-foreground hover:text-foreground inline-flex w-fit items-center gap-1 text-sm"
                >
                    <ChevronLeft aria-hidden className="size-4" />
                    {t.back}
                </Link>
                {body()}
            </div>
        </>
    );
}

RecordAccessLogEntry.layout = (props: Props): FrameProps => ({
    crumbs: [
        { nav: 'patients', href: '/patients' },
        props.record?.state === 'read' && props.record.value.name
            ? { title: props.record.value.name, href: recordHref(props.ehrId) }
            : { nav: 'record', href: recordHref(props.ehrId) },
        { nav: 'accessLog', href: recordHref(props.ehrId, 'access-log') },
        { nav: 'accessLogEntry' },
    ],
});
