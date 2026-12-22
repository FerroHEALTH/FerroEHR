// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Card,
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
} from '@ferrohealth/ui';
import { Head, Link } from '@inertiajs/react';

import { FailureNote } from '@/components/FailureNote';
import { useViewerMessages } from '@/lang';
import type { FrameProps } from '@/types/global';
import type { RegisterRow } from '@/types/view';

/** The page's props (`handlers::access::registers`). */
type Props = { registers: RegisterRow[] };

/**
 * The registers the access policy reads who is a professional, a care unit or a device from: each
 * with its source, how many entries it holds and when it last changed, read live from the CDR.
 */
export default function Registers({ registers }: Readonly<Props>) {
    const t = useViewerMessages().registers;
    const { number, moment } = useFormat();
    return (
        <>
            <Head title={t.registersTitle} />
            <div className="flex flex-col gap-6">
                <PageHeader title={t.registersTitle} description={t.registersLine} />
                <Card className="overflow-x-auto py-0">
                    <Table className="min-w-[720px]">
                        <TableCaption className="sr-only">{t.registersCaption}</TableCaption>
                        <TableHeader>
                            <TableRow>
                                <TableHead scope="col">{t.register}</TableHead>
                                <TableHead scope="col">{t.source}</TableHead>
                                <TableHead scope="col" className="text-right">
                                    {t.entries}
                                </TableHead>
                                <TableHead scope="col">{t.changed}</TableHead>
                                <TableHead scope="col">{t.state}</TableHead>
                            </TableRow>
                        </TableHeader>
                        <TableBody>
                            {registers.map(({ register, held }) => (
                                <TableRow key={register}>
                                    <TableCell className="font-medium">{t.registers[register]}</TableCell>
                                    <TableCell className="text-muted-foreground">{t.sources[register]}</TableCell>
                                    {held.state === 'read' ? (
                                        <>
                                            <TableCell className="text-right tabular-nums">
                                                {number(held.value.entries)}
                                            </TableCell>
                                            <TableCell className="text-muted-foreground whitespace-nowrap">
                                                {held.value.changed ? moment(held.value.changed) : t.never}
                                            </TableCell>
                                            <TableCell>
                                                <StatusBadge tone="ok">{t.live}</StatusBadge>
                                            </TableCell>
                                        </>
                                    ) : (
                                        <TableCell colSpan={3}>
                                            <FailureNote failure={held.failure} />
                                        </TableCell>
                                    )}
                                </TableRow>
                            ))}
                        </TableBody>
                    </Table>
                </Card>
                <p className="text-muted-foreground text-sm">
                    {t.registersNote}{' '}
                    <Link href="/parties" className="text-foreground font-medium underline-offset-4 hover:underline">
                        {t.openParties}
                    </Link>
                </p>
            </div>
        </>
    );
}

Registers.layout = (): FrameProps => ({
    crumbs: [{ nav: 'accessPolicy' }, { nav: 'registers' }],
});
