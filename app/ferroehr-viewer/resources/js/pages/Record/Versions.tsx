// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    DefinitionList,
    PageHeader,
    StatusBadge,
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

import { FailureNote } from '@/components/FailureNote';
import { RecordHeader } from '@/components/RecordHeader';
import { useViewerMessages } from '@/lang';
import { useCommitter } from '@/lib/committer';
import { compositionHref, recordHref } from '@/lib/ehr';
import { counted, fill } from '@/lib/format';
import { useReadingWords } from '@/lib/reading';
import { compare, readComposition } from '@/lib/rm';
import type { FrameProps } from '@/types/global';
import type { Part, PatientRow, Revision, ShownVersion } from '@/types/view';

/** The page's props (`handlers::composition::versions`). */
type Props = {
    ehrId: string;
    uid: string;
    record: Part<PatientRow>;
    revisions: Part<Revision[]>;
    version: Part<ShownVersion>;
    previous: Part<ShownVersion> | null;
    now: string;
};

/** The changes of the version shown against the one before it, line by line. */
function Changes({ version, previous }: Readonly<{ version: ShownVersion; previous: Part<ShownVersion> | null }>) {
    const t = useViewerMessages().versions;
    const how = useReadingWords();
    if (previous === null) return <p className="text-muted-foreground text-sm">{t.first}</p>;
    if (previous.state === 'failed') return <FailureNote failure={previous.failure} />;
    const before = previous.value.document ? readComposition(previous.value.document, how) : null;
    const after = version.document ? readComposition(version.document, how) : null;
    const from = previous.value.tree ?? '';
    const to = version.tree ?? '';
    const changes = after ? compare(before, after) : [];
    const changed = changes.filter((change) => change.before !== change.after);
    const added = changed.filter((change) => change.after !== null).length;
    const removed = changed.filter((change) => change.before !== null).length;
    return (
        <Card className="min-w-0">
            <CardHeader>
                <CardTitle>{fill(t.changes, { from, to })}</CardTitle>
                <CardDescription>{fill(t.tally, { added, removed })}</CardDescription>
            </CardHeader>
            <CardContent>
                {changed.length === 0 ? (
                    <p className="text-muted-foreground text-sm">{t.noChange}</p>
                ) : (
                    <Table>
                        <TableHeader>
                            <TableRow>
                                <TableHead>{`v${from}`}</TableHead>
                                <TableHead>{`v${to}`}</TableHead>
                            </TableRow>
                        </TableHeader>
                        <TableBody>
                            {changes.map((change) => (
                                <TableRow key={change.label}>
                                    <TableCell
                                        className={[
                                            'align-top',
                                            change.before === change.after
                                                ? 'text-muted-foreground'
                                                : change.before !== null &&
                                                  'bg-red-50 text-red-800 dark:bg-red-950/40 dark:text-red-300',
                                        ]
                                            .filter(Boolean)
                                            .join(' ')}
                                    >
                                        {change.before !== null ? `${change.label}: ${change.before}` : ''}
                                    </TableCell>
                                    <TableCell
                                        className={[
                                            'align-top',
                                            change.before === change.after
                                                ? 'text-muted-foreground'
                                                : change.after !== null &&
                                                  'bg-green-50 text-green-800 dark:bg-green-950/40 dark:text-green-300',
                                        ]
                                            .filter(Boolean)
                                            .join(' ')}
                                    >
                                        {change.after !== null ? `${change.label}: ${change.after}` : ''}
                                    </TableCell>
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
 * The versions of a composition: every revision with its commit and signature, the changes of a
 * version against the one before it, and the version's envelope.
 */
export default function RecordVersions({ ehrId, uid, record, revisions, version, previous, now }: Readonly<Props>) {
    const t = useViewerMessages().versions;
    const locale = useLocale();
    const how = useReadingWords();
    const { moment, number } = useFormat();
    const committerOf = useCommitter();
    const shown = version.state === 'read' ? version.value : null;
    const reading = shown?.document ? readComposition(shown.document, how) : null;
    const list = revisions.state === 'read' ? revisions.value : [];
    const latest = list[0];
    const name = shown?.name ?? '';
    return (
        <>
            <Head title={fill(t.title, { name })} />
            <div className="flex flex-col gap-6">
                <RecordHeader ehrId={ehrId} record={record} active="compositions" now={now} />
                <PageHeader
                    title={fill(t.title, { name })}
                    description={fill(t.line, {
                        template: reading?.facts.template ?? '',
                        object: `${uid.slice(0, 8)}…`,
                        count: counted(locale, list.length, t.count, number(list.length)),
                    })}
                    primary={
                        latest ? (
                            <Link href={compositionHref(ehrId, latest.uid)} className={buttonVariants()}>
                                {t.openLatest}
                            </Link>
                        ) : undefined
                    }
                    secondary={
                        <Link href={compositionHref(ehrId, uid)} className={buttonVariants({ variant: 'outline' })}>
                            {t.back}
                        </Link>
                    }
                />
                {revisions.state === 'failed' ? (
                    <FailureNote failure={revisions.failure} />
                ) : (
                    <Card className="min-w-0">
                        <CardContent>
                            <Table>
                                <TableCaption className="sr-only">{t.caption}</TableCaption>
                                <TableHeader>
                                    <TableRow>
                                        <TableHead>{t.version}</TableHead>
                                        <TableHead phone="under">{t.committed}</TableHead>
                                        <TableHead phone="hide">{t.committer}</TableHead>
                                        <TableHead phone="hide">{t.change}</TableHead>
                                        <TableHead>{t.compare}</TableHead>
                                    </TableRow>
                                </TableHeader>
                                <TableBody>
                                    {list.map((revision) => {
                                        const current = uid === revision.uid;
                                        return (
                                            <TableRow key={revision.uid} data-state={current ? 'selected' : undefined}>
                                                <TableCell
                                                    oneLine
                                                    className="font-medium tabular-nums"
                                                    under={
                                                        revision.commit
                                                            ? [
                                                                  {
                                                                      label: t.committed,
                                                                      value: moment(revision.commit.committed),
                                                                  },
                                                              ]
                                                            : []
                                                    }
                                                >
                                                    <Link
                                                        href={compositionHref(ehrId, revision.uid)}
                                                        className="hover:underline"
                                                    >
                                                        v{revision.tree ?? ''}
                                                    </Link>
                                                </TableCell>
                                                <TableCell phone="under" oneLine>
                                                    {revision.commit ? moment(revision.commit.committed) : ''}
                                                </TableCell>
                                                <TableCell phone="hide">
                                                    {revision.commit ? committerOf(revision.commit) : ''}
                                                </TableCell>
                                                <TableCell phone="hide">{revision.commit?.change ?? ''}</TableCell>
                                                <TableCell oneLine>
                                                    {revision.before === null ? (
                                                        <span className="text-muted-foreground">{t.base}</span>
                                                    ) : current ? (
                                                        <span className="font-medium">{t.shown}</span>
                                                    ) : (
                                                        <Link
                                                            href={`${compositionHref(ehrId, revision.uid)}/versions`}
                                                            className="hover:underline"
                                                        >
                                                            {fill(t.between, {
                                                                from: revision.before,
                                                                to: revision.tree ?? '',
                                                            })}
                                                        </Link>
                                                    )}
                                                </TableCell>
                                            </TableRow>
                                        );
                                    })}
                                </TableBody>
                            </Table>
                        </CardContent>
                    </Card>
                )}
                {version.state === 'failed' ? (
                    <FailureNote failure={version.failure} />
                ) : (
                    <div className="grid gap-6 lg:grid-cols-[1fr_20rem]">
                        <Changes version={version.value} previous={previous} />
                        <Card className="self-start">
                            <CardHeader>
                                <CardTitle>{fill(t.envelope, { number: version.value.tree ?? '' })}</CardTitle>
                            </CardHeader>
                            <CardContent>
                                <DefinitionList
                                    items={[
                                        {
                                            id: 'signature',
                                            label: t.signature,
                                            value: (
                                                <StatusBadge tone={version.value.signed ? 'ok' : 'neutral'}>
                                                    {version.value.signed ? t.signed : t.unsigned}
                                                </StatusBadge>
                                            ),
                                        },
                                        { id: 'lifecycle', label: t.lifecycle, value: version.value.lifecycle },
                                        { id: 'change', label: t.change, value: version.value.commit.change },
                                        {
                                            id: 'committed',
                                            label: t.committed,
                                            value: moment(version.value.commit.committed),
                                        },
                                        {
                                            id: 'committer',
                                            label: t.committer,
                                            value: committerOf(version.value.commit),
                                        },
                                        ...(version.value.commit.description
                                            ? [
                                                  {
                                                      id: 'description',
                                                      label: t.description,
                                                      value: version.value.commit.description,
                                                  },
                                              ]
                                            : []),
                                        ...(version.value.original
                                            ? [
                                                  {
                                                      id: 'received',
                                                      label: t.received,
                                                      value: version.value.original.system,
                                                  },
                                                  {
                                                      id: 'committed-there',
                                                      label: t.committedThere,
                                                      value: moment(version.value.original.commit.committed),
                                                  },
                                                  {
                                                      id: 'committer-there',
                                                      label: t.committerThere,
                                                      value: committerOf(version.value.original.commit),
                                                  },
                                              ]
                                            : []),
                                        {
                                            id: 'attestations',
                                            label: t.attestations,
                                            value: number(version.value.attestations),
                                        },
                                    ]}
                                />
                            </CardContent>
                        </Card>
                    </div>
                )}
            </div>
        </>
    );
}

RecordVersions.layout = (props: Props): FrameProps => ({
    crumbs: [
        { nav: 'patients', href: '/patients' },
        props.record.state === 'read' && props.record.value.name
            ? { title: props.record.value.name, href: recordHref(props.ehrId) }
            : { nav: 'record', href: recordHref(props.ehrId) },
        { nav: 'compositions', href: recordHref(props.ehrId, 'compositions') },
        { nav: 'versions' },
    ],
});
