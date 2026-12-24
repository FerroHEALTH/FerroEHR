// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Card,
    Field,
    FieldLabel,
    Input,
    PageHeader,
    SegmentedChoice,
    Table,
    TableBody,
    TableCaption,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
    useLocale,
} from '@ferrohealth/ui';
import { Head, Link, router } from '@inertiajs/react';
import { useState } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { useViewerMessages } from '@/lang';
import { counted } from '@/lib/format';
import { valueSetHref } from '@/lib/value-set';
import type { FrameProps } from '@/types/global';
import type { Part } from '@/types/view';

/** One value set (`views::terminology::ValueSetRow`). */
type Row = { id: string; title: string | null; version: string | null; codes: number | null };

/** The page's props (`views::terminology::ValueSets`). */
type ValueSets = {
    server: boolean;
    title: string;
    later: boolean;
    listing: Part<{ rows: Row[]; total: number | null; cursor: string | null }>;
};

/** The value sets of the terminology server or of the openEHR terminology, a page at a time. */
export default function ValueSetsPage({ sets }: Readonly<{ sets: ValueSets }>) {
    const t = useViewerMessages().valueSetList;
    const { number } = useFormat();
    const locale = useLocale();
    const [title, setTitle] = useState(sets.title);
    const { later, listing, server } = sets;
    const visit = (query: { server: boolean; title: string; cursor?: string }) =>
        router.get(
            '/terminology/value-sets',
            {
                from: query.server ? undefined : 'openehr',
                title: query.title === '' ? undefined : query.title,
                cursor: query.cursor,
            },
            { preserveState: true },
        );
    const read = listing.state === 'read' ? listing.value : null;
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader title={t.title} description={t.line} />
                <form
                    className="flex flex-wrap items-end gap-3"
                    onSubmit={(event) => {
                        event.preventDefault();
                        visit({ server, title: title.trim() });
                    }}
                >
                    <SegmentedChoice
                        label={t.from}
                        name="from"
                        choices={[
                            { value: 'server', label: t.server },
                            { value: 'openehr', label: t.openehr },
                        ]}
                        value={server ? 'server' : 'openehr'}
                        onChange={(value) => visit({ server: value === 'server', title: title.trim() })}
                    />
                    <Field className="min-w-40 flex-1 sm:max-w-sm sm:min-w-64">
                        <FieldLabel htmlFor="title">{t.filter}</FieldLabel>
                        <Input
                            id="title"
                            type="search"
                            value={title}
                            onChange={(event) => setTitle(event.target.value)}
                        />
                    </Field>
                    <Button type="submit" variant="outline">
                        {t.search}
                    </Button>
                </form>
                {listing.state === 'failed' ? <FailureNote failure={listing.failure} explain={t.unserved} /> : null}
                {read && read.rows.length === 0 ? <p className="text-muted-foreground text-sm">{t.none}</p> : null}
                {read && read.rows.length > 0 ? (
                    <Card className="overflow-x-auto py-0">
                        <Table>
                            <TableCaption className="sr-only">{t.caption}</TableCaption>
                            <TableHeader>
                                <TableRow>
                                    <TableHead>{t.set}</TableHead>
                                    <TableHead>{t.version}</TableHead>
                                    <TableHead>{t.codes}</TableHead>
                                </TableRow>
                            </TableHeader>
                            <TableBody>
                                {read.rows.map((row) => (
                                    <TableRow key={`${row.id} ${row.version ?? ''}`}>
                                        <TableCell>
                                            <Link href={valueSetHref(row.id)} className="flex flex-col hover:underline">
                                                <span className="font-medium">{row.title ?? row.id}</span>
                                                <span className="text-muted-foreground font-mono text-xs break-all">
                                                    {row.id}
                                                </span>
                                            </Link>
                                        </TableCell>
                                        <TableCell>{row.version}</TableCell>
                                        <TableCell className="tabular-nums">
                                            {row.codes === null ? (
                                                <span className="text-muted-foreground">{t.unknown}</span>
                                            ) : (
                                                number(row.codes)
                                            )}
                                        </TableCell>
                                    </TableRow>
                                ))}
                            </TableBody>
                        </Table>
                    </Card>
                ) : null}
                {read ? (
                    <div className="flex flex-wrap items-center gap-3">
                        {read.total === null ? null : (
                            <p className="text-muted-foreground mr-auto text-sm">
                                {counted(locale, read.total, t.count, number(read.total))}
                            </p>
                        )}
                        {later ? (
                            <Button variant="outline" size="sm" onClick={() => visit({ server, title: sets.title })}>
                                {t.first}
                            </Button>
                        ) : null}
                        {read.cursor === null ? null : (
                            <Button
                                variant="outline"
                                size="sm"
                                onClick={() => visit({ server, title: sets.title, cursor: read.cursor ?? undefined })}
                            >
                                {t.next}
                            </Button>
                        )}
                    </div>
                ) : null}
            </div>
        </>
    );
}

ValueSetsPage.layout = (): FrameProps => ({
    crumbs: [{ nav: 'definitions' }, { nav: 'terminology', href: '/terminology' }, { nav: 'valueSets' }],
});
