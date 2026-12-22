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
    Field,
    FieldLabel,
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
} from '@ferrohealth/ui';
import { Head, Link, usePage } from '@inertiajs/react';
import { Trash2Icon } from 'lucide-react';
import { useState } from 'react';

import { DeleteQueryVersion } from '@/components/DeleteQueryVersion';
import { RefusalAlert } from '@/components/RefusalAlert';
import { AqlText } from '@/components/AqlText';
import { StoredQueryHeader, storedCrumbs } from '@/components/StoredQueryHeader';
import { useViewerMessages } from '@/lang';
import { lineDiff, storedHref } from '@/lib/stored';
import type { FrameProps } from '@/types/global';
import type { Part, StoredDetail, StoredRevision } from '@/types/view';

/** The page's props (`handlers::stored::versions`). */
type Props = { query: Part<StoredDetail> };

/** One of the two versions a comparison reads, picked from every version. */
function VersionPick({
    id,
    label,
    value,
    versions,
    onChange,
}: Readonly<{
    id: string;
    label: string;
    value: string;
    versions: StoredRevision[];
    onChange: (value: string) => void;
}>) {
    return (
        <Field className="w-40">
            <FieldLabel htmlFor={id}>{label}</FieldLabel>
            <Select value={value} onValueChange={(picked) => onChange(String(picked))}>
                <SelectTrigger id={id}>
                    <SelectValue />
                </SelectTrigger>
                <SelectContent>
                    {versions.map((revision) => (
                        <SelectItem key={revision.version} value={revision.version}>
                            {revision.version}
                        </SelectItem>
                    ))}
                </SelectContent>
            </Select>
        </Field>
    );
}

/**
 * Every version of a stored query, highest first, each with when it was saved and a run of it; a line
 * comparison of two versions' AQL; and the deletion of one version after its version is typed.
 */
export default function StoredQueryVersions({ query }: Readonly<Props>) {
    const t = useViewerMessages().stored;
    const { moment } = useFormat();
    const { errors } = usePage().props as { errors?: Partial<Record<string, string>> };
    const versions = query.state === 'read' ? query.value.versions : [];
    const [newer, setNewer] = useState(versions[0]?.version ?? '');
    const [older, setOlder] = useState(versions[1]?.version ?? versions[0]?.version ?? '');
    const [deleting, setDeleting] = useState<string | null>(null);
    const aqlOf = (version: string) => versions.find((revision) => revision.version === version)?.aql ?? '';
    const diff = lineDiff(aqlOf(older), aqlOf(newer));
    const qualified = query.state === 'read' ? query.value.qualified : '';
    const kept = versions.find((revision) => revision.version !== deleting)?.version ?? null;
    return (
        <>
            <Head title={query.state === 'read' ? query.value.name : t.title} />
            <div className="flex flex-col gap-6">
                <RefusalAlert code={errors?.cdr} />
                <StoredQueryHeader query={query} active="versions" />
                {query.state === 'read' ? (
                    <>
                        <Card>
                            <CardContent>
                                <Table>
                                    <TableHeader>
                                        <TableRow>
                                            <TableHead>{t.version}</TableHead>
                                            <TableHead>{t.saved}</TableHead>
                                            <TableHead>
                                                <span className="sr-only">{t.run}</span>
                                            </TableHead>
                                        </TableRow>
                                    </TableHeader>
                                    <TableBody>
                                        {versions.map((revision, index) => (
                                            <TableRow key={revision.version}>
                                                <TableCell oneLine className="font-medium tabular-nums">
                                                    {revision.version}
                                                    {index === 0 ? (
                                                        <Badge variant="secondary" className="ml-2">
                                                            {t.latest}
                                                        </Badge>
                                                    ) : null}
                                                </TableCell>
                                                <TableCell oneLine className="text-muted-foreground">
                                                    {moment(revision.saved)}
                                                </TableCell>
                                                <TableCell oneLine className="text-right">
                                                    <Link
                                                        href={`${storedHref(qualified, 'run')}?version=${revision.version}`}
                                                        className={buttonVariants({ variant: 'outline', size: 'sm' })}
                                                        aria-label={`${t.run} ${revision.version}`}
                                                    >
                                                        {t.run}
                                                    </Link>
                                                </TableCell>
                                            </TableRow>
                                        ))}
                                    </TableBody>
                                </Table>
                            </CardContent>
                        </Card>
                        <Card>
                            <CardHeader className="flex flex-row flex-wrap items-end justify-between gap-4">
                                <CardTitle>{t.compare}</CardTitle>
                                <Button variant="outline" onClick={() => setDeleting(versions[0]?.version ?? null)}>
                                    <Trash2Icon aria-hidden="true" />
                                    {t.deleteA}
                                </Button>
                            </CardHeader>
                            <CardContent className="flex flex-col gap-4">
                                <div className="flex flex-wrap gap-4">
                                    <VersionPick
                                        id="older"
                                        label={t.compareFrom}
                                        value={older}
                                        versions={versions}
                                        onChange={setOlder}
                                    />
                                    <VersionPick
                                        id="newer"
                                        label={t.compareTo}
                                        value={newer}
                                        versions={versions}
                                        onChange={setNewer}
                                    />
                                </div>
                                {diff.every((line) => line.kind === 'same') ? (
                                    <p className="text-muted-foreground text-sm">{t.same}</p>
                                ) : (
                                    <AqlText label={t.compare}>
                                        {diff.map((line, index) => (
                                            <span
                                                key={`${String(index)}:${line.kind}`}
                                                className={
                                                    line.kind === 'added'
                                                        ? 'block bg-emerald-500/15'
                                                        : line.kind === 'removed'
                                                          ? 'block bg-red-500/15'
                                                          : 'block'
                                                }
                                            >
                                                {line.kind === 'added' ? '+ ' : line.kind === 'removed' ? '- ' : '  '}
                                                {line.text}
                                            </span>
                                        ))}
                                    </AqlText>
                                )}
                            </CardContent>
                        </Card>
                    </>
                ) : null}
            </div>
            {deleting !== null ? (
                <DeleteQueryVersion
                    qualified={qualified}
                    version={deleting}
                    kept={kept}
                    open
                    onOpenChange={(open) => {
                        if (!open) setDeleting(null);
                    }}
                >
                    <VersionPick
                        id="delete-version"
                        label={t.deleteWhich}
                        value={deleting}
                        versions={versions}
                        onChange={setDeleting}
                    />
                </DeleteQueryVersion>
            ) : null}
        </>
    );
}

StoredQueryVersions.layout = (props: Props): FrameProps => storedCrumbs(props.query);
