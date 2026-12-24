// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    CopyButton,
    DataTable,
    Field,
    FieldGroup,
    FieldLabel,
    Input,
    PageHeader,
    StatusBadge,
    type DataTableColumn,
    type PageSize,
    useFormat,
    useLocale,
} from '@ferrohealth/ui';
import { Head, router } from '@inertiajs/react';
import { useState } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { useViewerMessages } from '@/lang';
import { counted, fill } from '@/lib/format';
import { systemName } from '@/lib/terminology';
import { valueSetHref } from '@/lib/value-set';
import type { FrameProps } from '@/types/global';
import type { Part } from '@/types/view';

/** One code of the set (`views::value_set::Row`). */
type Row = { code: string; display: string | null; system: string | null };

/** The codes the CDR answered (`views::value_set::Codes`). */
type Codes = { version: string | null; listing: { rows: Row[]; total: number; index: number; size: PageSize } };

/** The page's props (`views::value_set::ValueSetPage`). */
type ValueSet = {
    id: string;
    terminology: string;
    codes: Part<Codes>;
    check: { code: string; held: Part<boolean> } | null;
};

/** The id a set of the terminology server is read under, which names no code system (`cdr::terminology::SERVER`). */
const SERVER = 'fhir';

/** A value set's page: its codes with their displays, and whether it holds a code. */
export default function ValueSetPage({ set }: Readonly<{ set: ValueSet }>) {
    const t = useViewerMessages().valueSet;
    const { number } = useFormat();
    const locale = useLocale();
    const [code, setCode] = useState(set.check?.code ?? '');
    const { check, codes, id, terminology } = set;
    const read = codes.state === 'read' ? codes.value : null;
    const systems = read?.listing.rows.some((row) => row.system !== null) ?? false;
    const [system, setSystem] = useState(terminology === SERVER ? (read?.listing.rows[0]?.system ?? '') : terminology);
    const answered = check !== null && check.code === code.trim() && terminology === system.trim() ? check : null;

    const visit = (query: { terminology: string; code: string }, page = 0, size?: PageSize) =>
        router.get(
            valueSetHref(id),
            {
                terminology: query.terminology === '' ? undefined : query.terminology,
                code: query.code === '' ? undefined : query.code,
                page: page === 0 ? undefined : page,
                size,
            },
            { preserveState: true, preserveScroll: true },
        );

    const columns: DataTableColumn<Row>[] = [
        {
            id: 'code',
            header: t.code,
            meta: { oneLine: true },
            enableSorting: false,
            cell: ({ row }) => <span className="font-mono text-sm">{row.original.code}</span>,
        },
        {
            id: 'display',
            header: t.display,
            meta: { phone: 'under' },
            enableSorting: false,
            cell: ({ row }) =>
                row.original.display ?? <span className="text-muted-foreground text-sm">{t.noDisplay}</span>,
        },
        ...(systems
            ? [
                  {
                      id: 'system',
                      header: t.system,
                      meta: { phone: 'under' as const },
                      enableSorting: false,
                      cell: ({ row }: { row: { original: Row } }) =>
                          row.original.system && systemName(row.original.system),
                  },
              ]
            : []),
    ];
    const line = [
        terminology === SERVER ? null : systemName(terminology),
        read?.version ? fill(t.version, { version: read.version }) : null,
        read ? counted(locale, read.listing.total, t.count, number(read.listing.total)) : null,
    ]
        .filter((part) => part !== null)
        .join(' · ');

    return (
        <>
            <Head title={id} />
            <div className="flex flex-col gap-6">
                <PageHeader
                    title={id}
                    description={line}
                    secondary={<CopyButton text={id} label={id.includes('://') ? t.copyUrl : t.copyId} />}
                />
                <div className="grid items-start gap-6 lg:grid-cols-[minmax(0,3fr)_minmax(0,2fr)]">
                    <section className="flex min-w-0 flex-col gap-2">
                        <h2 className="text-base font-semibold">{t.codes}</h2>
                        {codes.state === 'failed' ? (
                            <FailureNote failure={codes.failure} />
                        ) : (
                            <DataTable
                                caption={t.codes}
                                columns={columns}
                                rows={codes.value.listing.rows}
                                rowId={(row) => row.code}
                                page={codes.value.listing}
                                sorting={[]}
                                onSortingChange={() => undefined}
                                onPageChange={({ index, size }) =>
                                    visit({ terminology, code: check?.code ?? '' }, index, size)
                                }
                                empty={<p className="text-muted-foreground text-sm">{t.none}</p>}
                            />
                        )}
                    </section>
                    <Card>
                        <CardHeader>
                            <CardTitle>{t.validate}</CardTitle>
                        </CardHeader>
                        <CardContent>
                            <form
                                onSubmit={(event) => {
                                    event.preventDefault();
                                    visit(
                                        { terminology: system.trim(), code: code.trim() },
                                        read?.listing.index,
                                        read?.listing.size,
                                    );
                                }}
                            >
                                <FieldGroup>
                                    <Field>
                                        <FieldLabel htmlFor="system">{t.system}</FieldLabel>
                                        <Input
                                            id="system"
                                            className="font-mono"
                                            value={system}
                                            onChange={(event) => setSystem(event.target.value)}
                                            required
                                        />
                                    </Field>
                                    <Field>
                                        <FieldLabel htmlFor="code">{t.code}</FieldLabel>
                                        <Input
                                            id="code"
                                            className="font-mono"
                                            value={code}
                                            onChange={(event) => setCode(event.target.value)}
                                            required
                                        />
                                    </Field>
                                    <Button type="submit" variant="outline">
                                        {t.check}
                                    </Button>
                                </FieldGroup>
                            </form>
                            <div role="status" className="mt-4 empty:hidden">
                                {answered?.held.state === 'read' ? (
                                    <StatusBadge tone={answered.held.value ? 'ok' : 'warn'}>
                                        {answered.held.value ? t.held : t.notHeld}
                                    </StatusBadge>
                                ) : null}
                                {answered?.held.state === 'failed' ? (
                                    <FailureNote failure={answered.held.failure} />
                                ) : null}
                            </div>
                        </CardContent>
                    </Card>
                </div>
            </div>
        </>
    );
}

ValueSetPage.layout = (props: { set: ValueSet }): FrameProps => ({
    crumbs: [
        { nav: 'definitions' },
        { nav: 'terminology', href: '/terminology' },
        { nav: 'valueSets', href: '/terminology/value-sets' },
        { title: props.set.id },
    ],
});
