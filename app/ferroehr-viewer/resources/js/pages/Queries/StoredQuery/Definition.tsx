// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    CopyButton,
    DefinitionList,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
} from '@ferrohealth/ui';
import { Head } from '@inertiajs/react';

import { StoredQueryHeader, storedCrumbs } from '@/components/StoredQueryHeader';
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import type { FrameProps } from '@/types/global';
import type { Part, StoredDetail } from '@/types/view';

/** The page's props (`handlers::stored::definition`). */
type Props = { query: Part<StoredDetail> };

/** A stored query's latest AQL with a copy button, its parameters, and what the CDR records of it. */
export default function StoredQueryDefinition({ query }: Readonly<Props>) {
    const t = useViewerMessages().stored;
    const { moment } = useFormat();
    const detail = query.state === 'read' ? query.value : null;
    const latest = detail?.versions[0];
    return (
        <>
            <Head title={detail?.name ?? t.title} />
            <div className="flex flex-col gap-6">
                <StoredQueryHeader query={query} active="definition" />
                {detail && latest ? (
                    <div className="grid gap-6 lg:grid-cols-[minmax(0,2fr)_minmax(0,1fr)]">
                        <Card>
                            <CardHeader className="flex flex-row items-center justify-between gap-2">
                                <CardTitle>{fill(t.aqlOf, { version: latest.version })}</CardTitle>
                                <CopyButton text={latest.aql} label={t.copy} />
                            </CardHeader>
                            <CardContent>
                                <pre className="bg-muted overflow-x-auto rounded-md p-4 font-mono text-sm leading-relaxed">
                                    {latest.aql}
                                </pre>
                            </CardContent>
                        </Card>
                        <div className="flex flex-col gap-6">
                            <Card>
                                <CardHeader>
                                    <CardTitle>{t.parameters}</CardTitle>
                                </CardHeader>
                                <CardContent>
                                    {latest.parameters.length === 0 ? (
                                        <p className="text-muted-foreground text-sm">{t.noParameters}</p>
                                    ) : (
                                        <Table>
                                            <TableHeader>
                                                <TableRow>
                                                    <TableHead>{t.name}</TableHead>
                                                </TableRow>
                                            </TableHeader>
                                            <TableBody>
                                                {latest.parameters.map((name) => (
                                                    <TableRow key={name}>
                                                        <TableCell className="font-mono">{name}</TableCell>
                                                    </TableRow>
                                                ))}
                                            </TableBody>
                                        </Table>
                                    )}
                                </CardContent>
                            </Card>
                            <Card>
                                <CardHeader>
                                    <CardTitle>{t.about}</CardTitle>
                                </CardHeader>
                                <CardContent>
                                    <DefinitionList
                                        items={[
                                            {
                                                id: 'qualified',
                                                label: t.qualified,
                                                value: <span className="font-mono break-all">{detail.qualified}</span>,
                                            },
                                            { id: 'type', label: t.type, value: detail.kind },
                                            { id: 'version', label: t.version, value: latest.version },
                                            { id: 'saved', label: t.saved, value: moment(latest.saved) },
                                        ]}
                                    />
                                </CardContent>
                            </Card>
                        </div>
                    </div>
                ) : null}
            </div>
        </>
    );
}

StoredQueryDefinition.layout = (props: Props): FrameProps => storedCrumbs(props.query);
