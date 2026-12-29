// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Alert, AlertDescription, AlertTitle, useFormat } from '@ferrohealth/ui';
import { ArchiveIcon } from 'lucide-react';

import { useViewerMessages } from '@/lang';
import { archivedSince } from '@/lib/ehr';
import { fill } from '@/lib/format';
import type { Part, PatientRow } from '@/types/view';

/**
 * Says that the record is archived, on every page of it: its lists are AQL, which leaves archived
 * content out, so a list looks empty, or complete when a later write brought part of it back.
 */
export function ArchivedNote({ since }: Readonly<{ since: string }>) {
    const t = useViewerMessages().record;
    const { moment } = useFormat();
    return (
        <Alert>
            <ArchiveIcon aria-hidden="true" />
            <AlertTitle>{fill(t.archived, { since: moment(since) })}</AlertTitle>
            <AlertDescription>
                <p>
                    {`${t.archivedLine} ${t.archivedAsk}`}{' '}
                    <code className="font-mono text-xs">ferroehr archive restore-ehrs</code>
                </p>
            </AlertDescription>
        </Alert>
    );
}

/** What an empty list of `record` says: `none`, or that an archived record's content is not shown, and that another record can hold some. */
export function EmptyList({ record, none }: Readonly<{ record: Part<PatientRow>; none: string }>) {
    const t = useViewerMessages().record;
    const says = archivedSince(record) === null ? none : t.archivedEmpty;
    const others = record.state === 'read' && record.value.others.length > 0;
    return <p className="text-muted-foreground text-sm">{others ? `${says} ${t.othersEmpty}` : says}</p>;
}
