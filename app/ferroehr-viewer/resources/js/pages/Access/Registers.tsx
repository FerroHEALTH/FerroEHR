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
import type { Part } from '@/types/view';

/** A register of the access policy (`cdr::registers::Register`). */
type RegisterKey = 'professionals' | 'careUnits' | 'agents';

/** One register with what it holds (`views::access::RegisterRow`). */
type RegisterRow = { register: RegisterKey; held: Part<{ entries: number; changed: string | null }> };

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
                <Card className="overflow-clip py-0">
                    <Table>
                        <TableCaption className="sr-only">{t.registersCaption}</TableCaption>
                        <TableHeader>
                            <TableRow>
                                <TableHead scope="col">{t.register}</TableHead>
                                <TableHead scope="col" phone="under">
                                    {t.source}
                                </TableHead>
                                <TableHead scope="col" className="text-right">
                                    {t.entries}
                                </TableHead>
                                <TableHead scope="col" phone="under">
                                    {t.changed}
                                </TableHead>
                                <TableHead scope="col">{t.state}</TableHead>
                            </TableRow>
                        </TableHeader>
                        <TableBody>
                            {registers.map(({ register, held }) => (
                                <TableRow key={register}>
                                    <TableCell
                                        className="font-medium"
                                        under={[
                                            { label: t.source, value: t.sources[register] },
                                            ...(held.state === 'read'
                                                ? [
                                                      {
                                                          label: t.changed,
                                                          value: held.value.changed
                                                              ? moment(held.value.changed)
                                                              : t.never,
                                                      },
                                                  ]
                                                : []),
                                        ]}
                                    >
                                        {t.registers[register]}
                                    </TableCell>
                                    <TableCell phone="under" className="text-muted-foreground">
                                        {t.sources[register]}
                                    </TableCell>
                                    {held.state === 'read' ? (
                                        <>
                                            <TableCell oneLine className="text-right tabular-nums">
                                                {number(held.value.entries)}
                                            </TableCell>
                                            <TableCell phone="under" oneLine className="text-muted-foreground">
                                                {held.value.changed ? moment(held.value.changed) : t.never}
                                            </TableCell>
                                            <TableCell oneLine>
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
