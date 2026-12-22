// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    DefinitionList,
    JsonBlock,
    KeyText,
    LoggedNote,
    PageHeader,
    StatusBadge,
    Table,
    TableBody,
    TableCaption,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
    type Definition,
} from '@ferrohealth/ui';
import { Head, Link } from '@inertiajs/react';
import { ChevronLeft } from 'lucide-react';

import { FailureNote } from '@/components/FailureNote';
import { PatientCell, type Subject } from '@/components/PatientCell';
import { useViewerMessages } from '@/lang';
import { tones, type Action, type Outcome } from '@/lib/audit';
import { compositionHref } from '@/lib/ehr';
import { fill } from '@/lib/format';
import type { FrameProps } from '@/types/global';
import type { Part } from '@/types/view';

/** One agent of the record (`views::audit_record::Participant`). */
type Participant = { name: string | null; role: string | null; requestor: boolean; network: string | null };

/** One object of the record (`views::audit_record::Object`). */
type AuditObject = { id: string | null; name: string | null; kind: string | null };

/** One audit record as the page draws it (`views::audit_record::Shown`). */
type Shown = {
    recorded: string;
    event: string | null;
    operation: string | null;
    action: Action | null;
    outcome: Outcome | null;
    outcomeLine: string | null;
    source: string | null;
    requestId: string | null;
    participants: Participant[];
    subject: Subject;
    ehrId: string | null;
    objects: AuditObject[];
    document: string;
};

/** A composition's version uid: an object id, a system and a version (BASE `OBJECT_VERSION_ID`). */
const VERSION_UID = /^[0-9a-f-]{36}::[^:]+::\d+$/;

/** The event's facts, what the record leaves out left out here too. */
function Event({ record }: Readonly<{ record: Shown }>) {
    const words = useViewerMessages();
    const t = words.auditRecord;
    const { moment } = useFormat();
    const facts: [string, string, string | null][] = [
        ['kind', t.kind, record.event],
        ['action', t.action, record.action ? words.audit.actions[record.action] : null],
        ['time', t.time, moment(record.recorded)],
        ['source', t.source, record.source],
        ['outcome', t.outcomeLine, record.outcomeLine],
    ];
    const codes: [string, string, string | null][] = [
        ['operation', t.operation, record.operation],
        ['request', t.requestId, record.requestId],
    ];
    const items: Definition[] = [
        ...facts.flatMap(([id, label, value]) => (value ? [{ id, label, value }] : [])),
        ...codes.flatMap(([id, label, value]) =>
            value
                ? [
                      {
                          id,
                          label,
                          value: (
                              <code className="font-mono text-xs">
                                  <KeyText text={value} />
                              </code>
                          ),
                      },
                  ]
                : [],
        ),
    ];
    return (
        <Card className="min-w-0">
            <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-2">
                <CardTitle>
                    <h2>{t.event}</h2>
                </CardTitle>
                {record.outcome ? (
                    <StatusBadge tone={tones[record.outcome]}>{words.audit.outcomes[record.outcome]}</StatusBadge>
                ) : null}
            </CardHeader>
            <CardContent>
                <DefinitionList items={items} />
            </CardContent>
        </Card>
    );
}

/** Who took part, each with its role and address. */
function Participants({ participants }: Readonly<{ participants: Participant[] }>) {
    const t = useViewerMessages().auditRecord;
    return (
        <Card className="min-w-0">
            <CardHeader>
                <CardTitle>
                    <h2>{t.participants}</h2>
                </CardTitle>
            </CardHeader>
            <CardContent>
                <Table>
                    <TableCaption className="sr-only">{t.participants}</TableCaption>
                    <TableHeader>
                        <TableRow>
                            <TableHead>{t.who}</TableHead>
                            <TableHead phone="under">{t.role}</TableHead>
                            <TableHead>{t.requestor}</TableHead>
                            <TableHead phone="under">{t.network}</TableHead>
                        </TableRow>
                    </TableHeader>
                    <TableBody>
                        {participants.map((participant, index) => (
                            <TableRow key={`${index} ${participant.name ?? ''}`}>
                                <TableCell
                                    className="font-medium"
                                    under={[
                                        { label: t.role, value: participant.role },
                                        { label: t.network, value: participant.network },
                                    ]}
                                >
                                    {participant.name ?? ''}
                                </TableCell>
                                <TableCell phone="under">{participant.role ?? ''}</TableCell>
                                <TableCell oneLine>{participant.requestor ? t.yes : t.no}</TableCell>
                                <TableCell phone="under">{participant.network ?? ''}</TableCell>
                            </TableRow>
                        ))}
                    </TableBody>
                </Table>
            </CardContent>
        </Card>
    );
}

/** The patient and the objects the record names; a composition links to its version. */
function Objects({ record }: Readonly<{ record: Shown }>) {
    const t = useViewerMessages().auditRecord;
    const { ehrId, objects, subject } = record;
    const named = (object: AuditObject) => {
        const shown = <code className="font-mono text-xs">{object.id ?? ''}</code>;
        return ehrId && object.id && record.operation?.startsWith('composition_') && VERSION_UID.test(object.id) ? (
            <Link href={compositionHref(ehrId, object.id)} className="underline underline-offset-3">
                {shown}
            </Link>
        ) : (
            shown
        );
    };
    return (
        <Card className="min-w-0">
            <CardHeader>
                <CardTitle>
                    <h2>{t.objects}</h2>
                </CardTitle>
            </CardHeader>
            <CardContent>
                {subject.state === 'none' && objects.length === 0 ? (
                    <p className="text-muted-foreground text-sm">{t.noObjects}</p>
                ) : (
                    <Table>
                        <TableCaption className="sr-only">{t.objects}</TableCaption>
                        <TableHeader>
                            <TableRow>
                                <TableHead>{t.object}</TableHead>
                                <TableHead>{t.kind}</TableHead>
                                <TableHead phone="under">{t.detail}</TableHead>
                            </TableRow>
                        </TableHeader>
                        <TableBody>
                            {subject.state === 'none' ? null : (
                                <TableRow>
                                    <TableCell under={[{ label: t.detail, value: t.subject }]}>
                                        <PatientCell subject={subject} ehrId={ehrId} />
                                    </TableCell>
                                    <TableCell>{t.patient}</TableCell>
                                    <TableCell phone="under">{t.subject}</TableCell>
                                </TableRow>
                            )}
                            {objects.map((object, index) => (
                                <TableRow key={`${index} ${object.id ?? ''}`}>
                                    <TableCell under={[{ label: t.detail, value: object.name }]}>
                                        {named(object)}
                                    </TableCell>
                                    <TableCell>{object.kind ?? ''}</TableCell>
                                    <TableCell phone="under">{object.name ?? ''}</TableCell>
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
 * One record of the audit trail: its event, who took part, the patient and the objects it names,
 * and its stored document with the patient's identifier masked. Reading it is itself logged.
 */
export default function AuditRecord({ record }: Readonly<{ record: Part<Shown> }>) {
    const words = useViewerMessages();
    const t = words.auditRecord;
    const { moment } = useFormat();
    const shown = record.state === 'read' ? record.value : null;
    const title = shown
        ? fill(t.heading, {
              action: shown.operation ?? (shown.action ? words.audit.actions[shown.action] : t.title),
              time: moment(shown.recorded),
          })
        : t.title;
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <Link
                    href="/audit"
                    className="text-muted-foreground hover:text-foreground inline-flex w-fit items-center gap-1 text-sm"
                >
                    <ChevronLeft aria-hidden className="size-4" />
                    {t.back}
                </Link>
                <PageHeader title={title} description={t.line} />
                {record.state === 'failed' ? (
                    <FailureNote failure={record.failure} />
                ) : (
                    <div className="grid gap-6 lg:grid-cols-[minmax(0,3fr)_minmax(0,2fr)]">
                        <div className="flex min-w-0 flex-col gap-6">
                            <Event record={record.value} />
                            <Participants participants={record.value.participants} />
                            <Objects record={record.value} />
                        </div>
                        <Card className="min-w-0 self-start">
                            <CardHeader>
                                <CardTitle>
                                    <h2>{t.document}</h2>
                                </CardTitle>
                                <CardDescription>{t.documentLine}</CardDescription>
                            </CardHeader>
                            <CardContent>
                                <JsonBlock label={t.document} text={record.value.document} maxHeight="40rem" />
                            </CardContent>
                        </Card>
                    </div>
                )}
                <LoggedNote>{t.logged}</LoggedNote>
            </div>
        </>
    );
}

AuditRecord.layout = (): FrameProps => ({ crumbs: [{ nav: 'audit', href: '/audit' }, { nav: 'auditRecord' }] });
