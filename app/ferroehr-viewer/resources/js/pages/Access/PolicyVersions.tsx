// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Badge,
    Button,
    buttonVariants,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    PageHeader,
    Table,
    TableBody,
    TableCell,
    TableHead,
    useFormat,
} from '@ferrohealth/ui';
import { Head, Link } from '@inertiajs/react';
import { useState } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { FoldedHeader, FoldedRow } from '@/components/FoldedRow';
import { PolicyChanges } from '@/components/PolicyChanges';
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { POLICY, type PolicyChange, type VersionRow } from '@/lib/policy';
import type { FrameProps } from '@/types/global';
import type { Part } from '@/types/view';

/** The access policy's versions, newest first, each to read, and what the chosen one changed. */
export default function PolicyVersions({ versions }: Readonly<{ versions: Part<VersionRow[]> }>) {
    const t = useViewerMessages().policyVersions;
    const { moment, number } = useFormat();
    const rows = versions.state === 'read' ? versions.value : [];
    const [compared, setCompared] = useState<number | null>(rows[0]?.number ?? null);
    const chosen = rows.find((row) => row.number === compared);
    const members = (changes: PolicyChange[] | null) =>
        changes === null
            ? t.first
            : changes.length === 0
              ? t.same
              : [...new Set(changes.map((change) => t.members[change.member] ?? change.member))].join(', ');
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader
                    title={t.title}
                    description={t.line}
                    primary={
                        rows.length > 0 ? (
                            <Link href={`${POLICY}/edit`} className={buttonVariants()}>
                                {t.edit}
                            </Link>
                        ) : undefined
                    }
                />
                {versions.state === 'failed' ? (
                    <FailureNote failure={versions.failure} />
                ) : rows.length === 0 ? (
                    <p className="text-muted-foreground text-sm">{t.none}</p>
                ) : (
                    <Card className="py-0">
                        <Table>
                            <FoldedHeader name={t.version} folded={[t.committed, t.by, t.changed]}>
                                <TableHead>
                                    <span className="sr-only">{t.compare}</span>
                                </TableHead>
                            </FoldedHeader>
                            <TableBody>
                                {rows.map((row) => (
                                    <FoldedRow
                                        key={row.number}
                                        name={
                                            <span className="flex items-center gap-2">
                                                <Link
                                                    href={`${POLICY}/versions/${row.number}`}
                                                    className="font-medium whitespace-nowrap tabular-nums hover:underline"
                                                >
                                                    {fill(t.numbered, { number: number(row.number ?? 0) })}
                                                </Link>
                                                {row.live ? <Badge variant="secondary">{t.live}</Badge> : null}
                                            </span>
                                        }
                                        values={[
                                            { label: t.committed, value: moment(row.commit.committed), oneLine: true },
                                            { label: t.by, value: row.commit.committer ?? '' },
                                            { label: t.changed, value: members(row.changes) },
                                        ]}
                                    >
                                        <TableCell className="text-right">
                                            {row.changes === null ? null : (
                                                <Button
                                                    type="button"
                                                    variant="outline"
                                                    size="sm"
                                                    aria-pressed={row.number === compared}
                                                    aria-label={fill(t.compareOf, { number: number(row.number ?? 0) })}
                                                    onClick={() => setCompared(row.number)}
                                                >
                                                    {t.compare}
                                                </Button>
                                            )}
                                        </TableCell>
                                    </FoldedRow>
                                ))}
                            </TableBody>
                        </Table>
                    </Card>
                )}
                {chosen?.changes ? (
                    <Card aria-live="polite">
                        <CardHeader>
                            <CardTitle>{fill(t.changesOf, { number: number(chosen.number ?? 0) })}</CardTitle>
                        </CardHeader>
                        <CardContent>
                            {chosen.changes.length === 0 ? (
                                <p className="text-muted-foreground text-sm">{t.same}</p>
                            ) : (
                                <PolicyChanges changes={chosen.changes} />
                            )}
                        </CardContent>
                    </Card>
                ) : null}
            </div>
        </>
    );
}

PolicyVersions.layout = (): FrameProps => ({
    crumbs: [{ nav: 'accessPolicy' }, { nav: 'policy', href: POLICY }, { nav: 'versions' }],
});
