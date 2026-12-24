// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    PageHeader,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
} from '@ferrohealth/ui';
import { Head } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { ManagementOff } from '@/components/ManagementOff';
import { useViewerMessages } from '@/lang';
import type { FrameProps } from '@/types/global';
import type { Part } from '@/types/view';

/** The page's props (`handlers::server::activity`). */
type Props = {
    /** The management endpoints the CDR has switched off, by their setting. */
    off: string[];
    inFlight: Part<number>;
    pools: Part<DatabasePool[]>;
    tasks: Part<number>;
    queue: Part<number>;
    workers: Part<number>;
    memory: Part<number>;
};

/** One database pool's connections (`views::activity::Pool`). */
type DatabasePool = { name: string; inUse: number; idle: number };

/** One figure: its label, its value or the refusal of its read, and a caption; a dash where the CDR exports no such gauge. */
function Figure<T>({
    label,
    part,
    value,
    caption,
}: Readonly<{ label: string; part: Part<T>; value: (read: T) => string; caption?: ReactNode }>) {
    return (
        <Card>
            <CardHeader>
                <CardDescription>{label}</CardDescription>
                {part.state === 'read' ? (
                    <p className="text-2xl leading-normal font-medium tabular-nums">{value(part.value)}</p>
                ) : part.failure.kind === 'off' ? (
                    <p className="text-muted-foreground text-2xl leading-normal">–</p>
                ) : (
                    <FailureNote failure={part.failure} />
                )}
                {caption ? <p className="text-muted-foreground text-xs">{caption}</p> : null}
            </CardHeader>
        </Card>
    );
}

/**
 * The Activity page: the requests in flight, the database connections in use, the runtime's tasks and
 * the resident memory, each from the gauge the CDR last sampled, with the connections of each pool.
 */
export default function Activity(props: Readonly<Props>) {
    const t = useViewerMessages().serverActivity;
    const { number, bytes } = useFormat();
    const { pools } = props;
    const sum = (read: DatabasePool[], pick: (pool: DatabasePool) => number) =>
        read.reduce((total, pool) => total + pick(pool), 0);
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader title={t.title} description={t.line} />
                <ManagementOff endpoints={props.off} />
                {props.off.length > 0 ? null : (
                    <div className="grid gap-4 sm:grid-cols-2 xl:grid-cols-4">
                        <Figure label={t.inFlight} part={props.inFlight} value={number} />
                        <Figure
                            label={t.connections}
                            part={pools}
                            value={(read) => number(sum(read, (pool) => pool.inUse))}
                            caption={
                                pools.state === 'read'
                                    ? t.ofTotal(number(sum(pools.value, (pool) => pool.inUse + pool.idle)))
                                    : undefined
                            }
                        />
                        <Figure
                            label={t.tasks}
                            part={props.tasks}
                            value={number}
                            caption={
                                <>
                                    {props.queue.state === 'read' ? t.queue(number(props.queue.value)) : null}
                                    {props.queue.state === 'read' && props.workers.state === 'read' ? ' · ' : null}
                                    {props.workers.state === 'read' ? t.workers(number(props.workers.value)) : null}
                                </>
                            }
                        />
                        <Figure label={t.memory} part={props.memory} value={bytes} />
                    </div>
                )}
                {pools.state === 'read' && pools.value.length > 0 ? (
                    <Card>
                        <CardHeader>
                            <CardTitle>{t.pools}</CardTitle>
                        </CardHeader>
                        <CardContent>
                            <Table>
                                <TableHeader>
                                    <TableRow>
                                        <TableHead>{t.pool}</TableHead>
                                        <TableHead className="text-right">{t.inUse}</TableHead>
                                        <TableHead className="text-right">{t.idle}</TableHead>
                                    </TableRow>
                                </TableHeader>
                                <TableBody>
                                    {pools.value.map((pool) => (
                                        <TableRow key={pool.name}>
                                            <TableCell>
                                                <code className="font-mono text-xs">{pool.name}</code>
                                            </TableCell>
                                            <TableCell oneLine className="text-right tabular-nums">
                                                {number(pool.inUse)}
                                            </TableCell>
                                            <TableCell oneLine className="text-right tabular-nums">
                                                {number(pool.idle)}
                                            </TableCell>
                                        </TableRow>
                                    ))}
                                </TableBody>
                            </Table>
                        </CardContent>
                    </Card>
                ) : null}
                <p className="text-muted-foreground text-sm">{t.note}</p>
            </div>
        </>
    );
}

Activity.layout = (): FrameProps => ({ crumbs: [{ nav: 'server' }, { nav: 'serverActivity' }] });
