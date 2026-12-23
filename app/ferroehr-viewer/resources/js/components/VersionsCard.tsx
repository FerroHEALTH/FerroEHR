// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
} from '@ferrohealth/ui';

import { FailureNote } from '@/components/FailureNote';
import { useViewerMessages } from '@/lang';
import type { Part, Revision } from '@/types/view';

/**
 * The versions of one of a record's own objects, newest first: each one's number, commit time,
 * committer and the reason given for it. A version the CDR committed itself names no committer, so
 * it names the system the CDR runs as, `system`. `created` says how the first version came to be where
 * the object was not made with the EHR.
 */
export function VersionsCard({
    revisions,
    system,
    created,
}: Readonly<{ revisions: Part<Revision[]>; system: string; created?: string }>) {
    const t = useViewerMessages().ehrStatus;
    const { moment } = useFormat();
    const changes = created === undefined ? t.changes : { ...t.changes, creation: created };
    return (
        <Card className="min-w-0">
            <CardHeader>
                <CardTitle>{t.versions}</CardTitle>
            </CardHeader>
            <CardContent>
                {revisions.state === 'failed' ? (
                    <FailureNote failure={revisions.failure} />
                ) : (
                    <Table>
                        <TableHeader>
                            <TableRow>
                                <TableHead>{t.version}</TableHead>
                                <TableHead phone="under">{t.committed}</TableHead>
                                <TableHead phone="under">{t.committer}</TableHead>
                                <TableHead>{t.change}</TableHead>
                            </TableRow>
                        </TableHeader>
                        <TableBody>
                            {revisions.value.map((revision) => (
                                <TableRow key={revision.uid}>
                                    <TableCell
                                        oneLine
                                        className="font-medium tabular-nums"
                                        under={[
                                            {
                                                label: t.committed,
                                                value: revision.commit ? moment(revision.commit.committed) : '',
                                            },
                                            { label: t.committer, value: revision.commit?.committer ?? system },
                                        ]}
                                    >
                                        {revision.number === null ? '' : `v${revision.number}`}
                                    </TableCell>
                                    <TableCell phone="under" oneLine>
                                        {revision.commit ? moment(revision.commit.committed) : ''}
                                    </TableCell>
                                    <TableCell phone="under">{revision.commit?.committer ?? system}</TableCell>
                                    <TableCell>
                                        {revision.commit
                                            ? (revision.commit.description ??
                                              changes[revision.commit.change] ??
                                              revision.commit.change)
                                            : ''}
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
